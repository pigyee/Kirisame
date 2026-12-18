// SPDX-License-Identifier: AGPL-3.0-only
//! 最小可用的 WebDAV 客户端（RFC 4918 的子集），够用来和 Nextcloud、坚果云、
//! InfiniCLOUD、AList/OpenList 这类网盘同步存档。对应 C++ 版的 `WebDavClient.cpp`。
//!
//! 路径约定：每个方法的 `path` 参数都是相对于基准 URL 的路径，例如
//! `"kirisame-saves/v17/saves.tar"`；列目录返回的也是这种路径。百分号编码完全由这里
//! 负责，调用方给的始终是解码后的普通路径。
//!
//! 只有下载文件的 GET 跟随重定向。其余请求把 301/302 原样交给调用方判断：MKCOL 的
//! 301 表示"目录已存在"；而 PUT 被重定向后如果跟过去，会变成不带请求体的 GET，
//! 服务器回 200，上传"成功"却什么都没传上去。
//!
//! A minimal WebDAV client (a subset of RFC 4918), enough for syncing saves
//! with Nextcloud, Jianguoyun, InfiniCLOUD, AList/OpenList and similar
//! providers; the counterpart of `WebDavClient.cpp` in the C++ version.
//!
//! Path convention: the `path` argument of every method is relative to the
//! base URL, e.g. `"kirisame-saves/v17/saves.tar"`, and listings return the
//! same kind of path. Percent-encoding is handled entirely here; callers
//! always work with plain decoded paths.
//!
//! Only the GET that downloads a file follows redirects. Every other request
//! hands a 301/302 to the caller as is: a 301 on MKCOL means "the folder
//! already exists", and a redirected PUT would turn into a bodiless GET that
//! gets a 200 from the server, so the upload "succeeds" having sent nothing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::http::{
    HttpRequest, HttpResponse, escape_path_segment, percent_decode, perform, read_file,
};

/// PROPFIND 请求体：只要资源类型、大小和修改时间三项。
/// Body of a PROPFIND: asks for the resource type, size and modification time.
const PROPFIND_BODY: &str = "<?xml version=\"1.0\"?>\
     <D:propfind xmlns:D=\"DAV:\"><D:prop><D:resourcetype/>\
     <D:getcontentlength/><D:getlastmodified/></D:prop></D:propfind>";

/// 上传或下载一个文件的时间上限。
/// Time limit for uploading or downloading one file.
const FILE_TRANSFER_TIMEOUT: Duration = Duration::from_secs(120);

/// 建目录、刷新列表这类小请求的时间上限。
/// Time limit for small requests such as MKCOL or refreshing a listing.
const SHORT_TIMEOUT: Duration = Duration::from_secs(20);

/// 文件下载的响应体上限。Cap on the size of a downloaded file.
const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// 目录列表里的一项。One entry of a directory listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DavItem {
    /// 相对基准 URL 的路径。Path relative to the base URL.
    pub path: String,
    /// 是否为目录。Whether it is a directory.
    pub is_dir: bool,
    /// 文件大小（字节），目录为 0。Size in bytes; 0 for directories.
    pub size: i64,
    /// 修改时间（Unix 秒），服务器没给时为 0。
    /// Modification time (Unix seconds); 0 when the server sent none.
    pub mtime: i64,
}

/// 连接到一个 WebDAV 服务器的客户端。方法都是同步的，放到后台线程调用。
///
/// A client for one WebDAV server. The methods are synchronous; call them on
/// a background thread.
#[derive(Clone, Debug)]
pub struct WebDavClient {
    /// 形如 `https://dav.example.com/dav/`，末尾带一个斜杠。
    /// Like `https://dav.example.com/dav/`, with one trailing slash.
    base_url: String,
    /// `base_url` 的路径部分（已解码），例如 `/dav/`。
    /// The decoded path part of `base_url`, e.g. `/dav/`.
    base_path: String,
    user: String,
    password: String,
}

impl WebDavClient {
    /// 创建客户端。地址没写协议头时按 `https://` 处理。
    ///
    /// Creates the client. An address without a scheme is treated as
    /// `https://`.
    pub fn new(address: &str, user: impl Into<String>, password: impl Into<String>) -> Self {
        let mut base_url = if address.is_empty() || address.contains("://") {
            address.to_owned()
        } else {
            format!("https://{address}")
        };
        // 规范化成 scheme://host/path/，末尾恰好一个斜杠。
        // Normalize to scheme://host/path/ with exactly one trailing slash.
        while base_url.ends_with('/') || base_url.ends_with(' ') {
            base_url.pop();
        }
        base_url.push('/');
        // 记下 URL 的路径部分，之后用它把服务器返回的 href 换算成相对路径。服务器
        // 返回的 href 是解码过的，所以这里也解码，两边才比得上。
        //
        // Remember the path part; it converts hrefs returned by the server
        // into relative paths later. Those hrefs arrive decoded, so this is
        // decoded too and the two compare equal.
        let base_path = base_url
            .find("://")
            .and_then(|scheme| {
                base_url[scheme + 3..]
                    .find('/')
                    .map(|slash| slash + scheme + 3)
            })
            .map(|slash| percent_decode(&base_url[slash..]))
            .unwrap_or_else(|| "/".to_owned());
        Self {
            base_url,
            base_path,
            user: user.into(),
            password: password.into(),
        }
    }

    /// 把相对路径拼成完整 URL，逐段做百分号编码。
    ///
    /// Builds the full URL for a relative path, percent-encoding it segment
    /// by segment.
    fn url_for(&self, rel_path: &str) -> String {
        let mut url = self.base_url.clone();
        for (index, segment) in rel_path.split('/').enumerate() {
            if index > 0 {
                url.push('/');
            }
            url.push_str(&escape_path_segment(segment));
        }
        url
    }

    /// 把服务器返回的 href 换算成相对基准 URL 的路径。参数是**已经解码**的 href
    /// （见 [`parse_propfind`]），这里不再解码，否则文件名里的 `%` 会被解两次。
    ///
    /// 常见的是绝对路径（`/dav/kirisame-saves/1/...`），去掉路径前缀；少数服务器
    /// 给完整 URL 或相对路径。
    ///
    /// Turns an href returned by the server into a path relative to the base
    /// URL. The argument is an **already decoded** href (see
    /// [`parse_propfind`]); it is not decoded again here, or a `%` in a file
    /// name would be decoded twice.
    ///
    /// The usual form is an absolute path (`/dav/kirisame-saves/1/...`), from
    /// which the path prefix is stripped; a few servers send a full URL or a
    /// relative path instead.
    fn relative_path(&self, href_path: &str) -> String {
        let path = href_path
            .strip_prefix(self.base_url.as_str())
            .unwrap_or(href_path);
        // base_path 带着结尾的斜杠，比较时去掉；余下部分要么为空，要么以斜杠开头。
        // base_path keeps its trailing slash; drop it for the comparison. What
        // remains is either empty or starts with a slash.
        let base = self.base_path.trim_end_matches('/');
        match path
            .strip_prefix(base)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        {
            Some(rest) => rest.strip_prefix('/').unwrap_or(rest).to_owned(),
            // 不在基准路径之下：只去掉开头的斜杠。相对路径原样返回。
            // Outside the base path: only the leading slash goes. A relative
            // path is returned unchanged.
            None => path.strip_prefix('/').unwrap_or(path).to_owned(),
        }
    }

    /// 把解析出的条目换算成相对于基准 URL 的路径，并去掉目录自己的那一项。
    ///
    /// Turns parsed entries into paths relative to the base URL and drops the
    /// entry for the directory itself.
    fn relative_entries(&self, mut items: Vec<DavItem>, dir: &str) -> Vec<DavItem> {
        let dir_norm = dir.trim_end_matches('/');
        items.retain_mut(|item| {
            item.path = self.relative_path(&item.path);
            while item.path.len() > 1 && item.path.ends_with('/') {
                item.path.pop();
            }
            item.path != dir_norm
        });
        items
    }

    /// 构造一个带认证、不跟随重定向的请求。
    /// Builds an authenticated request that does not follow redirects.
    fn request(&self, method: &str, rel_path: &str) -> HttpRequest {
        let mut request = HttpRequest::new(method, self.url_for(rel_path));
        request.credentials = Some((self.user.clone(), self.password.clone()));
        request.follow_redirects = false;
        request
    }

    /// 试探连接：列出根目录。
    /// Checks the connection by listing the root folder.
    pub fn test_connection(&self) -> Result<Vec<DavItem>, String> {
        self.list("")
    }

    /// 列出一个目录（`PROPFIND`，`Depth: 1`）。目录不存在时得到空列表。
    ///
    /// Lists one directory (`PROPFIND` with `Depth: 1`). A missing folder
    /// yields an empty list.
    pub fn list(&self, dir: &str) -> Result<Vec<DavItem>, String> {
        let mut request = self.request("PROPFIND", dir);
        request.body = PROPFIND_BODY.as_bytes().to_vec();
        request.headers.push(("Depth".to_owned(), "1".to_owned()));
        request
            .headers
            .push(("Content-Type".to_owned(), "application/xml".to_owned()));
        let response = perform(&request);
        // 404 表示目录不存在，当作空列表而不是错误。
        // 404 means the folder does not exist: an empty list, not an error.
        if response.status == 404 {
            return Ok(Vec::new());
        }
        if !response.ok() && response.status != 207 {
            return Err(failure("PROPFIND", dir, &response));
        }
        let items = parse_propfind(&response.body)
            .map_err(|_| "PROPFIND: cannot parse multistatus response".to_owned())?;
        Ok(self.relative_entries(items, dir))
    }

    /// 逐级创建 `path` 的每一级目录（`MKCOL`）。
    ///
    /// 服务器对"已存在"回答 405 或 301，都算成功。409 不容忍：它说明上一级目录没有
    /// 建成功，应当报错而不是掩盖。
    ///
    /// Creates every level of `path` with `MKCOL`.
    ///
    /// Servers answer 405 or 301 for "already exists"; both count as success.
    /// 409 is not tolerated: it means an ancestor is missing, i.e. an earlier
    /// MKCOL silently failed, and must be reported rather than hidden.
    pub fn mkdir_deep(&self, path: &str) -> Result<(), String> {
        let mut created = String::new();
        for segment in path.split('/').filter(|segment| !segment.is_empty()) {
            created.push_str(segment);
            let mut request = self.request("MKCOL", &created);
            request.timeout = SHORT_TIMEOUT;
            let mut response = perform(&request);
            if !is_collection_ready(&response) {
                // 有些服务器要求集合地址以斜杠结尾，重试一次。
                // Some picky servers want a trailing slash on a collection:
                // retry once.
                request.url = self.url_for(&format!("{created}/"));
                response = perform(&request);
                if !is_collection_ready(&response) {
                    // 传输失败时用传输层的原因，否则摘一段服务器返回的内容。
                    // The transport's reason on a transport failure, else an
                    // excerpt of what the server sent.
                    let mut shown = response.clone();
                    if shown.error.is_empty() {
                        shown.error = shown.text().chars().take(120).collect();
                    }
                    return Err(failure("MKCOL", &created, &shown));
                }
            }
            created.push('/');
        }
        Ok(())
    }

    /// 把本地文件上传到 `remote_path`（`PUT`）。
    /// Uploads a local file to `remote_path` with `PUT`.
    pub fn upload_file(&self, local_path: &Path, remote_path: &str) -> Result<(), String> {
        let data =
            read_file(local_path).ok_or_else(|| format!("cannot read {}", local_path.display()))?;
        let mut request = self.request("PUT", remote_path);
        request.body = data;
        request.timeout = FILE_TRANSFER_TIMEOUT;
        request.headers.push((
            "Content-Type".to_owned(),
            "application/octet-stream".to_owned(),
        ));
        let response = perform(&request);
        if response.ok() {
            Ok(())
        } else {
            Err(failure("PUT", remote_path, &response))
        }
    }

    /// 把 `remote_path` 下载到 `local_path`，覆盖已有文件。先写到 `<local_path>.kr2dl`，
    /// 成功后再改名，所以不会留下下载了一半的文件。
    ///
    /// Downloads `remote_path` to `local_path`, overwriting an existing file.
    /// The data goes to `<local_path>.kr2dl` first and is renamed on success,
    /// so no half-downloaded file is left behind.
    pub fn download_file(&self, remote_path: &str, local_path: &Path) -> Result<(), String> {
        let mut request = self.request("GET", remote_path);
        request.timeout = FILE_TRANSFER_TIMEOUT;
        request.max_response_bytes = MAX_FILE_BYTES;
        // GET 是只读的，跟随重定向是安全的。
        // A GET only reads, so following redirects is safe.
        request.follow_redirects = true;
        let response = perform(&request);
        if !response.ok() {
            return Err(failure("GET", remote_path, &response));
        }
        let mut partial = local_path.as_os_str().to_os_string();
        partial.push(".kr2dl");
        let partial = PathBuf::from(partial);
        let written = std::fs::write(&partial, &response.body)
            .and_then(|()| std::fs::rename(&partial, local_path));
        if let Err(err) = written {
            let _ = std::fs::remove_file(&partial);
            return Err(format!(
                "cannot move downloaded file to {}: {err}",
                local_path.display()
            ));
        }
        Ok(())
    }

    /// 请求服务器丢掉某个目录的列表缓存（`PROPFIND`，`Depth: 0`，带 `Refresh: true`）。
    ///
    /// AList/OpenList 会缓存目录列表，刚建好的目录在下一次 PUT 看来可能还不存在，
    /// 于是返回 409。这个请求让缓存失效。尽力而为：任何 2xx、207 或 404 都算成功。
    ///
    /// Asks the server to drop its cached listing of a folder (`PROPFIND` with
    /// `Depth: 0` and `Refresh: true`).
    ///
    /// AList/OpenList cache directory listings, so a folder created a moment
    /// ago may be invisible to the next `PUT`, which then fails with 409. This
    /// request invalidates the cache. Best effort: any 2xx, 207 or 404 counts
    /// as success.
    pub fn refresh_listing(&self, dir: &str) -> Result<(), String> {
        let mut request = self.request("PROPFIND", dir);
        request.body = PROPFIND_BODY.as_bytes().to_vec();
        request.timeout = SHORT_TIMEOUT;
        request.headers.push(("Depth".to_owned(), "0".to_owned()));
        request
            .headers
            .push(("Refresh".to_owned(), "true".to_owned()));
        let response = perform(&request);
        if response.ok() || response.status == 207 || response.status == 404 {
            Ok(())
        } else {
            Err(failure("PROPFIND", dir, &response))
        }
    }

    /// 删除远端文件（`DELETE`）。文件本来就不存在（404）也算成功。
    ///
    /// Deletes a remote file with `DELETE`. A file that was never there (404)
    /// counts as success.
    pub fn remove(&self, remote_path: &str) -> Result<(), String> {
        let response = perform(&self.request("DELETE", remote_path));
        if response.ok() || response.status == 404 {
            Ok(())
        } else {
            Err(failure("DELETE", remote_path, &response))
        }
    }
}

/// 失败请求的说明：`<动作> <路径>: HTTP <状态码>`，后面跟原因（有的话）。同步服务
/// 靠 `HTTP 409` 这几个字识别冲突，所以格式别随意改。
///
/// Description of a failed request: `<verb> <path>: HTTP <status>`, followed
/// by the reason when there is one. The sync service recognizes a conflict by
/// the text `HTTP 409`, so do not change the format casually.
fn failure(verb: &str, target: &str, response: &HttpResponse) -> String {
    let reason = response.error.trim();
    if reason.is_empty() {
        format!("{verb} {target}: HTTP {}", response.status)
    } else {
        format!("{verb} {target}: HTTP {} {reason}", response.status)
    }
}

/// MKCOL 的结果是否可以当作"目录已经可用"。
/// Whether a MKCOL result means "the folder is usable now".
fn is_collection_ready(response: &HttpResponse) -> bool {
    response.ok() || response.status == 405 || response.status == 301
}

/// 解析 PROPFIND 的 207 响应。
///
/// 元素名不看命名空间：真实世界的服务器把 `DAV:`、`urn:...`、不带命名空间的写法
/// 混着用，libxml2 版也是按本地名匹配的。`href` 解码一次后原样返回，结尾的斜杠
/// 保留着（它是目录标记），换算成相对路径的事交给
/// [`WebDavClient::relative_entries`]。
///
/// Parses the 207 response of a PROPFIND.
///
/// Element names are matched without looking at the namespace: servers in the
/// wild mix `DAV:`, `urn:...` and no namespace at all, and the libxml2 version
/// matched local names too. Each `href` is decoded once and returned as is,
/// trailing slash included (it marks a folder); turning the paths relative is
/// the job of [`WebDavClient::relative_entries`].
fn parse_propfind(body: &[u8]) -> Result<Vec<DavItem>, roxmltree::Error> {
    let text = String::from_utf8_lossy(body);
    let document = roxmltree::Document::parse(&text)?;
    let mut items = Vec::new();
    for response in document
        .descendants()
        .filter(|node| node.is_element() && node.has_tag_name("response"))
    {
        let mut item = DavItem {
            path: String::new(),
            is_dir: false,
            size: 0,
            mtime: 0,
        };
        if let Some(href) = find_child(response, "href") {
            item.path = percent_decode(&node_text(href));
        }
        if let Some(prop) = find_child(response, "prop") {
            item.mtime = find_child(prop, "getlastmodified")
                .map_or(0, |node| parse_http_date(&node_text(node)));
            item.size = find_child(prop, "getcontentlength")
                .map_or(0, |node| leading_integer(&node_text(node)));
            item.is_dir = find_child(prop, "collection").is_some();
        }
        if !item.path.is_empty() {
            items.push(item);
        }
    }
    Ok(items)
}

/// 按"不看命名空间的本地名"查找第一个匹配的后代元素（包括 `root` 自己）。
/// Finds the first descendant of `root` (itself included) with the given
/// local name, whatever the namespace.
fn find_child<'a, 'input>(
    root: roxmltree::Node<'a, 'input>,
    name: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    root.descendants()
        .find(|node| node.is_element() && node.has_tag_name(name))
}

/// 元素的全部文字内容，对应 libxml2 的 `xmlNodeGetContent`。
/// All text content of an element, like `xmlNodeGetContent` of libxml2.
fn node_text(node: roxmltree::Node<'_, '_>) -> String {
    node.descendants()
        .filter(|node| node.is_text())
        .filter_map(|node| node.text())
        .collect()
}

/// 字符串开头的整数，对应 C++ 的 `atoll`；不是数字开头时为 0。
/// The integer at the start of the string, like `atoll` in C++; 0 when the
/// string does not start with digits.
fn leading_integer(text: &str) -> i64 {
    let digits: String = text
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().unwrap_or(0)
}

// --------------------------------------------------------------------- dates

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `text` 是否是月份的英文缩写（不分大小写）。
/// Whether `text` is an English month abbreviation (case-insensitive).
fn is_month_name(text: &str) -> bool {
    MONTHS.iter().any(|name| name.eq_ignore_ascii_case(text))
}

/// 解析 HTTP 的日期，返回 Unix 秒；无法识别时为 0。时区被忽略：HTTP 的日期总是 GMT。
///
/// 支持两种写法：`Sun, 06 Nov 1994 08:49:37 GMT` 和 `Sun Nov  6 08:49:37 1994`。
///
/// Parses an HTTP date into Unix seconds; 0 when unrecognized. The zone is
/// ignored: HTTP dates are always GMT.
///
/// Two spellings are understood: `Sun, 06 Nov 1994 08:49:37 GMT` and
/// `Sun Nov  6 08:49:37 1994`.
pub fn parse_http_date(text: &str) -> i64 {
    // 逗号只出现在第一种写法的周几后面，去掉后按空白切分。
    // Only the first spelling has a comma (after the weekday); drop commas
    // and split on whitespace.
    let without_commas = text.replace(',', " ");
    let fields: Vec<&str> = without_commas.split_whitespace().collect();
    // 两种写法可能都是五段，靠"哪一段是月份名"来区分。
    // Both spellings can be five fields long; which one is the month name
    // tells them apart.
    let (day, month, year, time) = match fields.as_slice() {
        // 周几 日 月 年 时间 [时区] / weekday day month year time [zone]
        [_, day, month, year, time, ..] if is_month_name(month) => (*day, *month, *year, *time),
        // 周几 月 日 时间 年 / weekday month day time year
        [_, month, day, time, year] if is_month_name(month) => (*day, *month, *year, *time),
        _ => return 0,
    };
    let Some(month) = MONTHS
        .iter()
        .position(|name| name.eq_ignore_ascii_case(month))
    else {
        return 0;
    };
    let month = month as u32 + 1;
    let (Ok(day), Ok(year)) = (day.parse::<u32>(), year.parse::<i64>()) else {
        return 0;
    };
    // 时、分、秒三段都要有，各自检查范围（25 点、61 分都不算）。
    // Hours, minutes and seconds must all be present and in range (25:00 is
    // not a time of day).
    let mut parts = time.split(':');
    let (Some(hour), Some(minute), Some(second), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return 0;
    };
    let (Ok(hour), Ok(minute), Ok(second)) = (
        hour.parse::<i64>(),
        minute.parse::<i64>(),
        second.parse::<i64>(),
    ) else {
        return 0;
    };
    if !(1..=31).contains(&day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !(0..60).contains(&second)
    {
        return 0;
    }
    days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second
}

/// 公历日期到 1970-01-01 的天数，可以为负。算法出自 Howard Hinnant 的
/// "days_from_civil"。
///
/// Days from 1970-01-01 to a civil date, possibly negative. Howard Hinnant's
/// `days_from_civil` algorithm.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    // 把年份挪成从 3 月开始，闰日就落在年末。
    // Shift the year to start in March so that the leap day ends up last.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_from_march = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * i64::from(month_from_march) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, is_dir: bool) -> DavItem {
        DavItem {
            path: path.to_owned(),
            is_dir,
            size: 0,
            mtime: 0,
        }
    }

    fn paths(items: &[DavItem]) -> Vec<&str> {
        items.iter().map(|item| item.path.as_str()).collect()
    }

    #[test]
    fn address_normalization() {
        let plain = WebDavClient::new("dav.example.com/dav", "", "");
        assert_eq!(plain.base_url, "https://dav.example.com/dav/");
        assert_eq!(plain.base_path, "/dav/");

        let explicit = WebDavClient::new("http://nas:8080/dav///", "", "");
        assert_eq!(explicit.base_url, "http://nas:8080/dav/");
        assert_eq!(explicit.base_path, "/dav/");

        // 没有路径部分时基准路径是 "/"。
        // Without a path part the base path is "/".
        let bare = WebDavClient::new("https://dav.example.com", "", "");
        assert_eq!(
            (bare.base_url.as_str(), bare.base_path.as_str()),
            ("https://dav.example.com/", "/")
        );

        // 用户把地址写成编码过的形式：路径部分解码后才能和服务器返回的 href 比较。
        // The address typed in percent-encoded form: the path part is decoded
        // so that it compares equal to the hrefs the server returns.
        let encoded = WebDavClient::new("https://dav.example.com/my%20dav", "", "");
        assert_eq!(encoded.base_path, "/my dav/");
    }

    #[test]
    fn urls_are_built_segment_by_segment() {
        let dav = WebDavClient::new("https://dav.example.com/dav", "", "");
        assert_eq!(dav.url_for(""), "https://dav.example.com/dav/");
        assert_eq!(
            dav.url_for("kirisame-saves/v17/saves.tar"),
            "https://dav.example.com/dav/kirisame-saves/v17/saves.tar"
        );
        // 空格和非 ASCII 字符被编码，斜杠保留。
        // Spaces and non-ASCII characters are encoded, slashes are kept.
        assert_eq!(
            dav.url_for("kirisame-saves/沙耶 之歌/saves.tar"),
            "https://dav.example.com/dav/kirisame-saves/%E6%B2%99%E8%80%B6%20%E4%B9%8B%E6%AD%8C/saves.tar"
        );
        // 以斜杠结尾的路径保留斜杠（集合地址）。
        // A trailing slash (a collection address) is kept.
        assert_eq!(
            dav.url_for("kirisame-saves/"),
            "https://dav.example.com/dav/kirisame-saves/"
        );
        // MKCOL 逐级建目录时拼出的路径里不应有双斜杠。
        // The paths built for MKCOL level by level must not contain a double
        // slash.
        assert_eq!(
            dav.url_for("kirisame-saves/v17"),
            "https://dav.example.com/dav/kirisame-saves/v17"
        );
    }

    #[test]
    fn hrefs_become_base_relative_paths() {
        let dav = WebDavClient::new("https://dav.example.com/dav", "", "");
        assert_eq!(
            dav.relative_path("/dav/kirisame-saves/v17/"),
            "kirisame-saves/v17/"
        );
        assert_eq!(dav.relative_path("/dav/"), "");
        assert_eq!(dav.relative_path("/dav"), "");
        // 不以斜杠结尾的基准路径不能把 /davx 当成自己的子路径。
        // /davx is not under the base path just because it shares a prefix.
        assert_eq!(dav.relative_path("/davx/file"), "davx/file");
        // 不是以 base_path 开头的绝对路径：只去掉开头的斜杠。
        // An absolute path outside base_path: only the leading slash goes.
        assert_eq!(dav.relative_path("/other/place"), "other/place");
        // 完整 URL 和相对路径形式的 href。
        // Hrefs in the form of a full URL and of a relative path.
        assert_eq!(
            dav.relative_path("https://dav.example.com/dav/kirisame-saves/v17/"),
            "kirisame-saves/v17/"
        );
        assert_eq!(
            dav.relative_path("kirisame-saves/v17"),
            "kirisame-saves/v17"
        );
    }

    #[test]
    fn listings_drop_the_directory_itself() {
        let dav = WebDavClient::new("https://dav.example.com/dav", "", "");

        // 根目录：服务器会把 /dav/ 自己列出来，不能当成一个叫 "dav" 的条目。
        // Root: the server lists /dav/ itself; that must not turn into an
        // entry called "dav".
        let listed = vec![item("/dav/", true), item("/dav/kirisame-saves/", true)];
        assert_eq!(paths(&dav.relative_entries(listed, "")), ["kirisame-saves"]);

        // 子目录：去掉自己，保留并规范化其他条目。
        // A subfolder: itself goes, the other entries stay, normalized.
        let listed = vec![
            item("/dav/kirisame-saves/v17/", true),
            item("/dav/kirisame-saves/v17/saves.tar", false),
            item("/dav/kirisame-saves/v99", true),
        ];
        assert_eq!(
            paths(&dav.relative_entries(listed, "kirisame-saves/v17/")),
            ["kirisame-saves/v17/saves.tar", "kirisame-saves/v99"]
        );

        // 文件名里带 % 时只解码一次。
        // A % in a file name is decoded exactly once.
        let body = br#"<D:multistatus xmlns:D="DAV:"><D:response><D:href>/dav/a%2520b/100%2520ready.dat</D:href>
            <D:propstat><D:prop><D:resourcetype/></D:prop></D:propstat></D:response></D:multistatus>"#;
        let listed = parse_propfind(body).unwrap();
        assert_eq!(
            paths(&dav.relative_entries(listed, "")),
            ["a%20b/100%20ready.dat"]
        );
    }

    #[test]
    fn propfind_responses_are_parsed_namespace_agnostically() {
        // 常见的带 DAV: 命名空间的写法。The usual DAV: namespace spelling.
        let dav_namespaced = br#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:">
  <D:response>
    <D:href>/dav/kirisame-saves/</D:href>
    <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>
  </D:response>
  <D:response>
    <D:href>/dav/kirisame-saves/v17/</D:href>
    <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype>
      <D:getlastmodified>Wed, 06 Nov 2024 08:49:37 GMT</D:getlastmodified></D:prop></D:propstat>
  </D:response>
  <D:response>
    <D:href>/dav/kirisame-saves/v17/saves.tar</D:href>
    <D:propstat><D:prop><D:resourcetype/>
      <D:getcontentlength>10240</D:getcontentlength>
      <D:getlastmodified>Thu, 07 Nov 2024 09:00:00 GMT</D:getlastmodified></D:prop></D:propstat>
  </D:response>
</D:multistatus>"#;
        assert_eq!(
            parse_propfind(dav_namespaced).unwrap(),
            vec![
                DavItem {
                    path: "/dav/kirisame-saves/".into(),
                    is_dir: true,
                    size: 0,
                    mtime: 0
                },
                DavItem {
                    path: "/dav/kirisame-saves/v17/".into(),
                    is_dir: true,
                    size: 0,
                    mtime: 1_730_882_977
                },
                DavItem {
                    path: "/dav/kirisame-saves/v17/saves.tar".into(),
                    is_dir: false,
                    size: 10_240,
                    mtime: 1_730_970_000
                },
            ]
        );

        // 不带命名空间、href 已编码、带默认命名空间的写法。
        // No namespace, an encoded href, and a default namespace.
        let plain = br#"<?xml version="1.0"?>
<multistatus xmlns="urn:uuid:c2f41010-65b3-11da-a38d-00123f589e74">
  <response><href>/dav/a%20b/saves.tar</href><propstat><prop><getcontentlength>7</getcontentlength></prop></propstat></response>
  <response><href>/dav/%E6%B2%99%E8%80%B6/</href><propstat><prop><resourcetype><collection/></resourcetype></prop></propstat></response>
</multistatus>"#;
        assert_eq!(
            parse_propfind(plain).unwrap(),
            vec![
                DavItem {
                    path: "/dav/a b/saves.tar".into(),
                    is_dir: false,
                    size: 7,
                    mtime: 0
                },
                DavItem {
                    path: "/dav/沙耶/".into(),
                    is_dir: true,
                    size: 0,
                    mtime: 0
                },
            ]
        );

        // 不是 XML 时报错，调用方据此给出错误信息。
        // Something that is not XML is an error; the caller turns it into a
        // message.
        assert!(parse_propfind(b"<html><body>404</body>").is_err());
        // 没有链接的条目被跳过。Entries without an href are skipped.
        assert!(
            parse_propfind(b"<multistatus><response><propstat/></response></multistatus>")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn http_dates() {
        // RFC 9110 里的例子。An example from RFC 9110.
        assert_eq!(
            parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"),
            784_111_777
        );
        assert_eq!(parse_http_date("Sun Nov  6 08:49:37 1994"), 784_111_777);
        assert_eq!(
            parse_http_date("Thu, 07 Nov 2024 09:00:00 GMT"),
            1_730_970_000
        );
        // 闰日和纪元之前。A leap day and a date before the epoch.
        assert_eq!(
            parse_http_date("Thu, 29 Feb 2024 00:00:00 GMT"),
            1_709_164_800
        );
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), 0);
        assert_eq!(
            parse_http_date("Sat, 01 Jan 2000 00:00:00 GMT"),
            946_684_800
        );
        // 纪元之前是负数，不能被截成 0。
        // Dates before the epoch are negative and must not be clamped to 0.
        assert_eq!(parse_http_date("Wed, 31 Dec 1969 23:59:59 GMT"), -1);
        // 没有 GMT 后缀的写法。The first spelling without the GMT suffix.
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37"), 784_111_777);
        for junk in [
            "",
            "yesterday",
            "Sun, 99 Nut 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 25:00:00 GMT",
            "Sun, 06 Nov 1994 08:49",
            "Sun, 06 Nov 1994",
        ] {
            assert_eq!(parse_http_date(junk), 0, "{junk:?}");
        }
    }

    #[test]
    fn leading_integers() {
        assert_eq!(leading_integer("10240"), 10_240);
        assert_eq!(leading_integer(" 42 bytes"), 42);
        assert_eq!(leading_integer(""), 0);
        assert_eq!(leading_integer("n/a"), 0);
    }
}
