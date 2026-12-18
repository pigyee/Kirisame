// SPDX-License-Identifier: AGPL-3.0-only
//! HTTP 客户端，外加几个把工作挪出界面线程的小工具。对应 C++ 版的 `Http.cpp`。
//!
//! 请求是同步的，必须在后台线程里调用（见 [`run_async`]），否则会卡住界面。底层用
//! ureq（纯 Rust，TLS 静态链接），行为尽量贴近 C++ 版用的 libcurl：
//!
//! - 自动请求并解压 gzip；
//! - 带 `Kirisame-Library/1.0` 的 User-Agent；
//! - 超时覆盖整个请求；
//! - 传输失败（连不上、超时、证书错误）时 `status` 为 0，原因在 `error` 里；
//! - 任何 HTTP 状态码都原样返回，由调用方判断成败——WebDAV 要处理 207，VNDB 要处理 429。
//!
//! 与 libcurl 的差别：认证只支持 Basic，而且是预先发送的，不支持 Digest / NTLM。
//! 常用的 WebDAV 网盘（坚果云、Nextcloud、AList/OpenList、InfiniCLOUD 等）都支持
//! Basic，所以够用。
//!
//! HTTP client plus a few helpers for moving work off the UI thread; the
//! counterpart of `Http.cpp` in the C++ version.
//!
//! Requests are synchronous and must be made on a background thread (see
//! [`run_async`]) or they freeze the UI. The transport is ureq (pure Rust,
//! statically linked TLS), tuned to behave like the libcurl of the C++ version:
//!
//! - gzip is requested and decompressed transparently;
//! - the User-Agent is `Kirisame-Library/1.0`;
//! - the timeout covers the whole request;
//! - on a transport failure (no connection, timeout, certificate error)
//!   `status` is 0 and the reason is in `error`;
//! - every HTTP status is returned as is and the caller decides: WebDAV has
//!   to deal with 207, VNDB with 429.
//!
//! Difference from libcurl: only Basic authentication, sent up front; Digest
//! and NTLM are not supported. The usual WebDAV providers (Jianguoyun,
//! Nextcloud, AList/OpenList, InfiniCLOUD, ...) all accept Basic, which is
//! enough here.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

/// 发给所有服务器的 User-Agent。User-Agent sent to every server.
pub const USER_AGENT: &str = "Kirisame-Library/1.0";

/// 请求的默认超时时间。Default timeout of a request.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// 默认的响应体大小上限（16 MiB），防止异常的服务器把内存吃光。
/// Default cap on the response body (16 MiB) so that a misbehaving server
/// cannot exhaust memory.
const DEFAULT_MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;

/// 跟随重定向时最多跳几次。Maximum number of redirects followed.
const MAX_REDIRECTS: u32 = 10;

/// 一个 HTTP 请求。字段都可以直接改，[`HttpRequest::new`] 给出默认值。
/// One HTTP request. Every field is public; [`HttpRequest::new`] fills in the
/// defaults.
#[derive(Clone, Debug)]
pub struct HttpRequest {
    /// 完整的 URL。Full URL.
    pub url: String,
    /// HTTP 动词，`"PROPFIND"`、`"MKCOL"` 这样的也可以。
    /// HTTP verb; `"PROPFIND"` or `"MKCOL"` work too.
    pub method: String,
    /// 请求体，没有就是空的。Request body; empty for none.
    pub body: Vec<u8>,
    /// 额外的请求头，按 `(`名字`, `值`)` 存放。
    /// Extra headers, stored as `(name, value)` pairs.
    pub headers: Vec<(String, String)>,
    /// Basic 认证的用户名和密码；`None` 表示不带认证。
    /// User name and password for Basic authentication; `None` for no
    /// authentication.
    pub credentials: Option<(String, String)>,
    /// 整个请求的时间上限。Time limit for the whole request.
    pub timeout: Duration,
    /// 响应体的大小上限，超过即按传输失败处理。
    /// Maximum response body size; larger bodies count as transport failures.
    pub max_response_bytes: u64,
    /// 是否跟随重定向。WebDAV 的写操作要关掉它，原因见 `webdav.rs`。
    /// Whether redirects are followed. WebDAV writes turn it off; `webdav.rs`
    /// explains why.
    pub follow_redirects: bool,
}

impl HttpRequest {
    /// 用默认值造一个请求：不带请求体、30 秒超时、跟随重定向。
    /// Creates a request with defaults: no body, a 30 second timeout,
    /// redirects followed.
    pub fn new(method: &str, url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            method: method.to_owned(),
            body: Vec::new(),
            headers: Vec::new(),
            credentials: None,
            timeout: DEFAULT_TIMEOUT,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            follow_redirects: true,
        }
    }

    /// GET 请求。A GET request.
    pub fn get(url: impl Into<String>) -> Self {
        Self::new("GET", url)
    }
}

/// 一个 HTTP 响应。
/// One HTTP response.
#[derive(Clone, Debug)]
pub struct HttpResponse {
    /// HTTP 状态码；传输失败时为 0。
    /// HTTP status code; 0 on a transport failure.
    pub status: u16,
    /// 响应体。Response body.
    pub body: Vec<u8>,
    /// 传输失败的原因，成功时为空串。
    /// Reason of a transport failure; empty on success.
    pub error: String,
}

impl HttpResponse {
    /// 状态码在 200 到 299 之间。True for a status between 200 and 299.
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// 响应体按 UTF-8 解码成文字，非法的字节被替换掉。
    /// The body as text, decoded as UTF-8 with invalid bytes replaced.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// 发出请求并等待响应。同步调用，只应该在后台线程里使用。
///
/// Sends the request and waits for the response. Synchronous; meant for a
/// background thread only.
pub fn perform(request: &HttpRequest) -> HttpResponse {
    // 每个请求单独建一个 Agent：超时和重定向策略都是按请求给的，而这些是 Agent 级
    // 别的配置；请求本来就不频繁，重复建 Agent 的开销可以忽略。
    //
    // A fresh Agent per request: timeouts and redirect policy are per request
    // here, but they are Agent-level settings. Requests are infrequent, so
    // building an Agent each time costs nothing noticeable.
    let config = ureq::Agent::config_builder()
        // 非 2xx 也作为正常响应返回，由调用方判断。
        // Non-2xx responses are returned normally; callers decide.
        .http_status_as_error(false)
        .user_agent(USER_AGENT)
        // PROPFIND、MKCOL 这类方法默认不被允许。Methods such as PROPFIND and
        // MKCOL are not allowed by default.
        .allow_non_standard_methods(true)
        .timeout_global(Some(request.timeout))
        .max_redirects(if request.follow_redirects {
            MAX_REDIRECTS
        } else {
            0
        })
        .build();
    let agent: ureq::Agent = config.into();

    let failure = |error: String| HttpResponse {
        status: 0,
        body: Vec::new(),
        error,
    };

    let mut builder = ureq::http::Request::builder()
        .method(request.method.as_str())
        .uri(request.url.as_str());
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    if let Some((user, password)) = &request.credentials {
        builder = builder.header(
            "Authorization",
            format!("Basic {}", base64(format!("{user}:{password}").as_bytes())),
        );
    }
    let outgoing = match builder.body(request.body.clone()) {
        Ok(outgoing) => outgoing,
        Err(err) => return failure(err.to_string()),
    };

    let mut response = match agent.run(outgoing) {
        Ok(response) => response,
        Err(err) => return failure(err.to_string()),
    };
    let body = response
        .body_mut()
        .with_config()
        .limit(request.max_response_bytes)
        .read_to_vec();
    match body {
        Ok(body) => HttpResponse {
            status: response.status().as_u16(),
            body,
            error: String::new(),
        },
        Err(err) => failure(err.to_string()),
    }
}

// ------------------------------------------------------------------ encoding

// curl_easy_escape 只保留字母、数字和 - . _ ~，其余一律转义；这里保持一致，这样
// 同一个远端路径在两个实现里得到同一个 URL。
// curl_easy_escape keeps letters, digits and - . _ ~ and escapes everything
// else; the same rule here, so one remote path yields the same URL in both
// implementations.
const PATH_SEGMENT_SAFE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// 对 URL 路径里的一个分段做百分号编码。`/` 也会被编码，所以一次只能传一段。
/// Percent-encodes one segment of a URL path. `/` is encoded too, so pass one
/// segment at a time.
pub fn escape_path_segment(segment: &str) -> String {
    utf8_percent_encode(segment, PATH_SEGMENT_SAFE).to_string()
}

/// 解开百分号编码（服务器返回的 href 是编码过的）。不是合法 `%XX` 的部分原样保留。
///
/// Undoes percent-encoding (hrefs returned by servers are encoded). Anything
/// that is not a valid `%XX` is kept as is.
pub fn percent_decode(text: &str) -> String {
    percent_decode_str(text).decode_utf8_lossy().into_owned()
}

/// 标准 Base64（带填充），只用于拼 Basic 认证头。
/// Standard Base64 with padding; only used for the Basic authentication header.
fn base64(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let bytes = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let packed = (u32::from(bytes[0]) << 16) | (u32::from(bytes[1]) << 8) | u32::from(bytes[2]);
        let symbol = |shift: u32| ALPHABET[(packed >> shift) as usize & 63] as char;
        out.push(symbol(18));
        out.push(symbol(12));
        out.push(if chunk.len() > 1 { symbol(6) } else { '=' });
        out.push(if chunk.len() > 2 { symbol(0) } else { '=' });
    }
    out
}

// ------------------------------------------------------------------- threads

/// 把 `work` 放到后台线程执行，完成后在界面线程里调用 `done` 并传入结果。
///
/// 可以从任何线程调用。`work` 里发生 panic 时 `done` 不会被调用（C++ 版吞掉工作
/// 线程里的异常，结果一样）：后台任务的失败要靠结果值本身表达。
///
/// Runs `work` on a background thread and calls `done` with its result on the
/// UI thread.
///
/// May be called from any thread. If `work` panics, `done` is never called
/// (the C++ version swallows exceptions from worker threads, with the same
/// outcome): failures of a background task have to be expressed in the result
/// value itself.
pub fn run_async<T, W, D>(work: W, done: D)
where
    T: Send + 'static,
    W: FnOnce() -> T + Send + 'static,
    D: FnOnce(T) + Send + 'static,
{
    std::thread::spawn(move || {
        let result = work();
        on_main(move || done(result));
    });
}

/// 把 `function` 安排到界面线程执行，可以从任何线程调用。
///
/// Schedules `function` to run on the UI thread; may be called from any
/// thread.
pub fn on_main(function: impl FnOnce() + Send + 'static) {
    glib::idle_add_once(function);
}

// ----------------------------------------------------------------------- fs

/// 读出整个文件；读不了（不存在、没有权限）时返回 `None`。
/// Reads a whole file; `None` when it cannot be read (missing, no
/// permission).
pub fn read_file(path: &Path) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .read_to_end(&mut data)
        .ok()?;
    Some(data)
}

/// 先写到 `<path>.kr2libtmp` 再改名覆盖 `path`，所以读的一方永远不会看到写了一半
/// 的文件。
///
/// Writes to `<path>.kr2libtmp` first and renames it over `path`, so a reader
/// never sees a half-written file.
pub fn write_file_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut temporary = PathBuf::from(path);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".kr2libtmp");
    temporary.set_file_name(name);
    let result = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(data)?;
        file.sync_all()
    })();
    if let Err(err) = result {
        let _ = std::fs::remove_file(&temporary);
        return Err(err);
    }
    std::fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsupport::{CannedServer, Reply};

    #[test]
    fn base64_matches_known_vectors() {
        for (input, expected) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input), expected);
        }
        // 认证头里的冒号照常编码。The colon of the credentials is encoded as
        // is.
        assert_eq!(base64(b"alice:secret"), "YWxpY2U6c2VjcmV0");
    }

    #[test]
    fn path_segments_round_trip() {
        for segment in [
            "saves.tar",
            "savedata (1)",
            "沙耶之歌",
            "100% sure",
            "a+b?c#d",
            "ümlaut",
        ] {
            assert_eq!(
                percent_decode(&escape_path_segment(segment)),
                segment,
                "{segment}"
            );
        }
        // 与 curl_easy_escape 相同：只保留字母数字和 - . _ ~。
        // Same as curl_easy_escape: only letters, digits and - . _ ~ stay.
        assert_eq!(escape_path_segment("a-b_c.d~e/f g"), "a-b_c.d~e%2Ff%20g");
        assert_eq!(percent_decode("a%2Fb%20c"), "a/b c");
        // 不完整的转义原样保留。Incomplete escapes are kept.
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn atomic_write_leaves_no_temporary_file() {
        let dir = std::env::temp_dir().join(format!("kirisame-http-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested/saves.tar");
        assert!(write_file_atomic(&path, b"x").is_err());
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        write_file_atomic(&path, b"first").unwrap();
        write_file_atomic(&path, b"second").unwrap();
        assert_eq!(read_file(&path).unwrap(), b"second");
        // 临时文件在改名后不复存在。No temporary file survives the rename.
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        assert!(read_file(&dir.join("missing")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sends_method_path_headers_and_body() {
        let server = CannedServer::start(vec![Reply::ok("hi")]);
        let mut request = HttpRequest::new("PROPFIND", format!("{}/dav/a%20b", server.url));
        request.body = b"<propfind/>".to_vec();
        request.headers.push(("Depth".to_owned(), "1".to_owned()));
        request.credentials = Some(("alice".to_owned(), "secret".to_owned()));
        let response = perform(&request);
        assert_eq!(
            (response.status, response.text().as_str()),
            (200, "hi"),
            "{}",
            response.error
        );

        // 请求行、认证头、请求体都按预期发出。
        // The request line, the Authorization header and the body go out as
        // expected.
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        let sent = &requests[0];
        // 路径里已有的百分号编码保持原样，不会被再编码一次。
        // Percent-escapes already in the path stay as they are.
        assert_eq!(
            (sent.method.as_str(), sent.path.as_str()),
            ("PROPFIND", "/dav/a%20b")
        );
        assert_eq!(sent.header("Authorization"), Some("Basic YWxpY2U6c2VjcmV0"));
        assert_eq!(sent.header("Depth"), Some("1"));
        assert_eq!(sent.header("User-Agent"), Some(USER_AGENT));
        assert_eq!(sent.body, b"<propfind/>");
    }

    #[test]
    fn every_status_is_returned_to_the_caller() {
        for status in [200u16, 201, 204, 207, 301, 401, 404, 409, 429, 500] {
            let reason = match status {
                200 => "OK",
                201 => "Created",
                204 => "No Content",
                207 => "Multi-Status",
                301 => "Moved Permanently",
                401 => "Unauthorized",
                404 => "Not Found",
                409 => "Conflict",
                429 => "Too Many Requests",
                _ => "Internal Server Error",
            };
            let server = CannedServer::start(vec![Reply::status(status, reason).with_body("hi")]);
            // 这个测试只关心状态码，重定向交给下一个测试。
            // This test is about status codes only; redirects have their own.
            let mut request = HttpRequest::get(&server.url);
            request.follow_redirects = false;
            let response = perform(&request);
            assert_eq!(response.status, status, "{}", response.error);
            assert!(response.error.is_empty());
            assert_eq!(response.ok(), (200..300).contains(&status));
            // 204 按规定没有响应体，客户端会忽略它。204 has no body by
            // definition and the client ignores it.
            assert_eq!(response.text(), if status == 204 { "" } else { "hi" });
        }
    }

    #[test]
    fn redirects_are_followed_only_when_asked() {
        let target = CannedServer::start(vec![Reply::ok("ok")]);
        let redirect = Reply::status(301, "Moved Permanently").with_header("Location", &target.url);
        let redirecting = CannedServer::start(vec![redirect.clone(), redirect]);

        let followed = perform(&HttpRequest::get(&redirecting.url));
        assert_eq!(
            (followed.status, followed.text().as_str()),
            (200, "ok"),
            "{}",
            followed.error
        );
        assert_eq!(target.requests().len(), 1);

        // 关闭重定向时 301 原样返回给调用方。
        // With redirects off the 301 reaches the caller as is.
        let mut request = HttpRequest::get(&redirecting.url);
        request.follow_redirects = false;
        let response = perform(&request);
        assert_eq!(response.status, 301);
        assert_eq!(target.requests().len(), 1);
    }

    #[test]
    fn transport_failures_report_status_zero() {
        // 超时。Timeout.
        let slow = CannedServer::start(vec![Reply::ok("").delayed(Duration::from_millis(400))]);
        let mut request = HttpRequest::get(&slow.url);
        request.timeout = Duration::from_millis(150);
        let response = perform(&request);
        assert_eq!(response.status, 0, "{}", response.error);
        assert!(!response.ok());
        assert!(!response.error.is_empty());

        // 连不上。No listener.
        let response = perform(&HttpRequest::get("http://127.0.0.1:9/"));
        assert_eq!(response.status, 0, "{}", response.error);

        // 声明的响应体比上限大。A declared body larger than the limit.
        let big = CannedServer::start(vec![Reply::ok("").with_header("Content-Length", "100000")]);
        let mut request = HttpRequest::get(&big.url);
        request.max_response_bytes = 1000;
        let response = perform(&request);
        assert_eq!(response.status, 0, "{}", response.error);
    }

    #[test]
    fn background_results_arrive_on_the_main_loop() {
        // 没有显示服务器也能跑：手动驱动全局主循环，直到回调把结果交回来。
        // Works without a display: the global main loop is driven by hand until
        // the callback delivers the result.
        let (sender, receiver) = std::sync::mpsc::channel();
        run_async(
            || 21 * 2,
            move |value| {
                let _ = sender.send(value);
            },
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            // 把排队的回调跑掉。Run the queued callbacks.
            while glib::MainContext::default().iteration(false) {}
            if let Ok(value) = receiver.try_recv() {
                assert_eq!(value, 42);
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the callback never ran"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_followed_redirect_turns_a_write_into_a_bodiless_get() {
        // 这就是 webdav.rs 里写操作不跟随重定向的原因：PUT 这类请求收到 301/302 后
        // 跟着重定向走，会变成不带请求体的 GET，服务器回 200，客户端以为上传成功了，
        // 其实什么都没传上去。
        //
        // This is why writes do not follow redirects in webdav.rs: after a 301
        // or 302, a followed PUT and the like turns into a bodiless GET, the
        // server answers 200 and the client believes the upload succeeded when
        // nothing was sent.
        for (method, status, reason) in [
            ("PUT", 301, "Moved Permanently"),
            ("PUT", 302, "Found"),
            ("MKCOL", 301, "Moved Permanently"),
            ("PROPFIND", 302, "Found"),
        ] {
            let server = CannedServer::start(vec![
                Reply::status(status, reason).with_header("Location", "/elsewhere"),
                Reply::ok("ok"),
            ]);
            let mut request = HttpRequest::new(method, format!("{}/saves.tar", server.url));
            request.body = b"payload".to_vec();
            let response = perform(&request);
            assert_eq!(
                (response.status, response.text().as_str()),
                (200, "ok"),
                "{method} {status}"
            );
            let requests = server.requests();
            assert_eq!(requests.len(), 2, "{method} {status}");
            assert_eq!(
                (
                    requests[1].method.as_str(),
                    requests[1].path.as_str(),
                    requests[1].body.as_slice()
                ),
                ("GET", "/elsewhere", &b""[..]),
                "{method} {status}: the redirected request lost its body"
            );
        }

        // 307/308 要求原样重发请求体，ureq 不做这件事，直接算传输失败。
        // 307/308 ask for the body to be resent as is; ureq does not do that
        // and reports a transport failure instead.
        for (status, reason) in [(307, "Temporary Redirect"), (308, "Permanent Redirect")] {
            let server = CannedServer::start(vec![
                Reply::status(status, reason).with_header("Location", "/elsewhere"),
            ]);
            let mut request = HttpRequest::new("PUT", format!("{}/saves.tar", server.url));
            request.body = b"payload".to_vec();
            let response = perform(&request);
            assert_eq!(response.status, 0, "{status}: {}", response.error);
            assert_eq!(server.requests().len(), 1, "{status}");
        }
    }
}
