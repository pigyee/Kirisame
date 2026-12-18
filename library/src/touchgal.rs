// SPDX-License-Identifier: AGPL-3.0-only
//! TouchGal（<https://www.touchgal.ink>）的元数据客户端。对应 C++ 版的
//! `TouchGalClient.cpp`。
//!
//! 只用到一个端点：`POST /api/search`（KunGal 框架）。站点在 Cloudflare 后面，所以
//! 请求带上和它的网页前端相同的请求头。返回的是中文名、AVIF 封面图、0 到 10 的评分和
//! 类型 / 语言 / 平台标签，统一解析成 [`MetaEntry`]，编号形如 `tg:<unique_id>`。
//!
//! 站点换过域名，所以准备了两个镜像：前一个被 Cloudflare 拦下（403）、连不上或者
//! 返回了看不懂的内容时，自动换下一个。
//!
//! 方法是同步的，放到后台线程调用（见 [`crate::http::run_async`]）。
//!
//! Metadata client for TouchGal (<https://www.touchgal.ink>); the counterpart
//! of `TouchGalClient.cpp` in the C++ version.
//!
//! Only one endpoint is used: `POST /api/search` (KunGal framework). The
//! site sits behind Cloudflare, so the request carries the same headers as
//! the site's own web front end. It returns Chinese names, AVIF banners, a
//! 0-10 rating and type / language / platform tags, all parsed into
//! [`MetaEntry`] with an id of the form `tg:<unique_id>`.
//!
//! The site has changed domains, so two mirrors are tried: when the first is
//! blocked by Cloudflare (403), cannot be reached or answers something
//! unreadable, the next one is used.
//!
//! The method is synchronous; call it on a background thread (see
//! [`crate::http::run_async`]).

use std::time::Duration;

use serde_json::{Value, json};

use crate::http::{HttpRequest, perform};
use crate::meta::MetaEntry;

/// 站点的镜像，按尝试顺序排列。先试 `.ink`，它是当前的主域名。
/// The mirrors of the site, in the order they are tried. `.ink` comes first;
/// it is the current main domain.
const DEFAULT_HOSTS: [&str; 2] = ["https://www.touchgal.ink", "https://www.touchgal.top"];

/// 单个请求的超时时间。Timeout of one request.
const TIMEOUT: Duration = Duration::from_secs(20);

/// 连接到 TouchGal 的客户端。方法都是同步的，放到后台线程调用。
///
/// A client for TouchGal. The methods are synchronous; call them on a
/// background thread.
#[derive(Clone, Debug)]
pub struct TouchGalClient {
    /// 依次尝试的站点地址。The site addresses to try in turn.
    hosts: Vec<String>,
    timeout: Duration,
}

impl Default for TouchGalClient {
    /// 使用默认的两个镜像。Uses the two default mirrors.
    fn default() -> Self {
        Self {
            hosts: DEFAULT_HOSTS
                .iter()
                .map(|host| (*host).to_owned())
                .collect(),
            timeout: TIMEOUT,
        }
    }
}

impl TouchGalClient {
    /// 使用默认镜像的客户端。A client with the default mirrors.
    pub fn new() -> Self {
        Self::default()
    }

    /// 只尝试给定的站点地址，按给出的顺序。用于测试，站点再换域名时也可以用它
    /// 临时指定。
    ///
    /// Tries only the given site addresses, in order. Meant for tests, and
    /// for pointing the client elsewhere when the site moves again.
    pub fn with_hosts(hosts: &[&str]) -> Self {
        Self {
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            timeout: TIMEOUT,
        }
    }

    /// 按标题搜索（名称、别名、标签、简介都在搜索范围内）。
    ///
    /// Searches by title (name, aliases, tags and introduction are all
    /// searched).
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<MetaEntry>, String> {
        let body = build_body(query, limit);
        let mut last_error = None;
        for host in &self.hosts {
            let mut request = HttpRequest::new("POST", format!("{host}/api/search"));
            request.body = body.as_bytes().to_vec();
            request.timeout = self.timeout;
            request
                .headers
                .push(("Content-Type".to_owned(), "application/json".to_owned()));
            add_browser_headers(&mut request, host);
            let response = perform(&request);
            if response.status == 403 {
                // Cloudflare 的人机验证：换下一个镜像。
                // A Cloudflare challenge: try the next mirror.
                last_error = Some("blocked by Cloudflare (403)".to_owned());
                continue;
            }
            if !response.ok() {
                last_error = Some(if response.status == 0 {
                    response.error
                } else {
                    format!("HTTP {}", response.status)
                });
                continue;
            }
            match parse_response(&response.body) {
                Ok(entries) => return Ok(entries),
                Err(error) => last_error = Some(error),
            }
        }
        // 所有镜像都不行：报告最后一个原因。
        // No mirror worked: report the last reason.
        Err(last_error.unwrap_or_else(|| "no connection".to_owned()))
    }
}

/// 加上和站点网页前端相同的请求头。接口在 Cloudflare 后面，浏览器里的同源请求
/// 能通过，所以照着它的请求签名发（站点自己的前端也是这么发的）。
///
/// Adds the same headers as the site's web front end. The API sits behind
/// Cloudflare and lets same-origin browser requests through, so the browser
/// request signature is mirrored (as the site's own front end sends it).
fn add_browser_headers(request: &mut HttpRequest, host: &str) {
    request.headers.push((
        "Accept".to_owned(),
        "application/json, text/plain, */*".to_owned(),
    ));
    request
        .headers
        .push(("Referer".to_owned(), format!("{host}/")));
    request.headers.push(("Origin".to_owned(), host.to_owned()));
    request
        .headers
        .push(("x-requested-with".to_owned(), "kun-fetch".to_owned()));
    request.headers.push((
        "Cookie".to_owned(),
        "kun-patch-setting-store|state|data|kunNsfwEnable=sfw".to_owned(),
    ));
}

/// 构造 `/api/search` 的请求体。`queryString` 是一个**字符串**，内容是 JSON 编码的
/// 筛选条件数组——接口就是这么设计的，不是笔误。
///
/// Builds the body for `/api/search`. `queryString` is a **string** holding a
/// JSON-encoded array of filters; that is how the API is designed, not a
/// typo.
fn build_body(query: &str, limit: usize) -> String {
    let filters = serde_json::to_string(&json!([{ "type": "keyword", "name": query }]))
        .expect("a JSON value always serializes");
    json!({
        "queryString": filters,
        "limit": limit,
        "searchOption": {
            "searchInIntroduction": true,
            "searchInAlias": true,
            "searchInTag": true,
        },
        "page": 1,
        "selectedType": "all",
        "selectedLanguage": "all",
        "selectedPlatform": "all",
        "sortField": "resource_update_time",
        "sortOrder": "desc",
        "selectedYears": ["all"],
        "selectedMonths": ["all"],
    })
    .to_string()
}

/// 解析 `/api/search` 的响应。
///
/// Parses the response of `/api/search`.
fn parse_response(body: &[u8]) -> Result<Vec<MetaEntry>, String> {
    let unreadable = || "unexpected TouchGal response".to_owned();
    let document: Value = serde_json::from_slice(body).map_err(|_| unreadable())?;
    let games = document
        .get("galgames")
        .and_then(Value::as_array)
        .ok_or_else(unreadable)?;
    Ok(games.iter().filter_map(parse_entry).collect())
}

/// 把响应里的一个游戏转成 [`MetaEntry`]。连编号都没有的条目被跳过，因为没有编号
/// 就既不能回查也不能打开页面。
///
/// Turns one game of the response into a [`MetaEntry`]. An entry without even
/// an id is skipped: without an id it can be neither looked up again nor
/// opened in a browser.
fn parse_entry(game: &Value) -> Option<MetaEntry> {
    // 不同部署的编号字段名不一样，下划线和驼峰都遇到过。
    // The id field is spelled differently between deployments; both the
    // snake_case and the camelCase spelling have been seen.
    let unique_id = ["unique_id", "uniqueId"]
        .iter()
        .map(|key| text(game, key))
        .find(|id| !id.is_empty())?;
    let mut tags = Vec::new();
    for key in ["type", "language", "platform"] {
        for value in game
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(value) = value.as_str().filter(|value| !value.is_empty()) {
                tags.push(value.to_owned());
            }
        }
    }
    Some(MetaEntry {
        id: format!("tg:{unique_id}"),
        title: text(game, "name").to_owned(),
        cover_url: text(game, "banner").to_owned(),
        // 站点显示的就是 0 到 10 分，不用换算。
        // The site shows 0 to 10 already; no conversion.
        rating: game
            .get("rating_stat")
            .and_then(|stats| stats.get("avg_overall"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        tags,
        ..Default::default()
    })
}

/// 字符串字段；缺失或类型不对时为空串。
/// A string field; empty when missing or of the wrong type.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::Source;
    use crate::testsupport::{CannedServer, Reply};

    /// 一条形似真实接口的响应。One response shaped like the real API.
    const SAMPLE: &str = r#"{"galgames":[{
        "unique_id":"a1b2c3",
        "name":"沙耶之歌",
        "banner":"https://img.touchgal.ink/banner/a1b2c3.avif",
        "rating_stat":{"avg_overall":8.6,"count_overall":1200},
        "type":["galgame"],
        "language":["简体中文"],
        "platform":["PC"]
    },{
        "uniqueId":"d4e5",
        "name":"素晴日",
        "banner":"https://img.touchgal.ink/banner/d4e5.avif",
        "rating_stat":{"avg_overall":9.1},
        "type":["galgame"],
        "language":[],
        "platform":["PC","Switch"]
    },{
        "name":"没有编号的条目"
    }],"total":2}"#;

    #[test]
    fn the_request_body_matches_the_site_api() {
        let body: Value = serde_json::from_str(&build_body("沙耶 \"quotes\" 之歌", 30)).unwrap();
        // queryString 是字符串，里面才是数组。
        // queryString is a string that holds the array.
        let filters: Value = serde_json::from_str(
            body["queryString"]
                .as_str()
                .expect("queryString is a string"),
        )
        .unwrap();
        assert_eq!(
            filters,
            json!([{ "type": "keyword", "name": "沙耶 \"quotes\" 之歌" }])
        );
        assert_eq!(body["limit"], json!(30));
        assert_eq!(body["page"], json!(1));
        assert_eq!(
            body["searchOption"],
            json!({ "searchInIntroduction": true, "searchInAlias": true, "searchInTag": true })
        );
        assert_eq!(body["selectedType"], json!("all"));
        assert_eq!(body["selectedLanguage"], json!("all"));
        assert_eq!(body["selectedPlatform"], json!("all"));
        assert_eq!(body["sortField"], json!("resource_update_time"));
        assert_eq!(body["sortOrder"], json!("desc"));
        assert_eq!(body["selectedYears"], json!(["all"]));
        assert_eq!(body["selectedMonths"], json!(["all"]));
    }

    #[test]
    fn entries_are_parsed_from_the_response() {
        let entries = parse_response(SAMPLE.as_bytes()).expect("the response parses");
        assert_eq!(entries.len(), 2, "the entry without an id is skipped");
        assert_eq!(
            entries[0],
            MetaEntry {
                id: "tg:a1b2c3".into(),
                title: "沙耶之歌".into(),
                cover_url: "https://img.touchgal.ink/banner/a1b2c3.avif".into(),
                rating: 8.6,
                tags: vec!["galgame".into(), "简体中文".into(), "PC".into()],
                ..Default::default()
            }
        );
        assert_eq!(entries[0].source(), Some(Source::TouchGal));
        // 驼峰拼法的编号字段。The camelCase spelling of the id field.
        assert_eq!(entries[1].id, "tg:d4e5");
        assert_eq!(entries[1].tags, ["galgame", "PC", "Switch"]);

        for body in ["", "not json", "[]", r#"{"galgames":3}"#, r#"{"data":[]}"#] {
            assert_eq!(
                parse_response(body.as_bytes()),
                Err("unexpected TouchGal response".to_owned()),
                "{body:?}"
            );
        }
        assert_eq!(
            parse_response(br#"{"galgames":[]}"#).unwrap(),
            Vec::<MetaEntry>::new()
        );
    }

    #[test]
    fn search_posts_to_the_first_mirror() {
        let server = CannedServer::start(vec![Reply::ok(SAMPLE)]);
        let client = TouchGalClient::with_hosts(&[&server.url]);
        let entries = client.search("沙耶之歌", 20).expect("the search succeeds");
        assert_eq!(entries.len(), 2);

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        let sent = &requests[0];
        assert_eq!(
            (sent.method.as_str(), sent.path.as_str()),
            ("POST", "/api/search")
        );
        assert_eq!(sent.header("Content-Type"), Some("application/json"));
        // 和站点网页前端相同的请求头。The same headers as the site's web front end.
        assert_eq!(
            sent.header("Accept"),
            Some("application/json, text/plain, */*")
        );
        assert_eq!(
            sent.header("Referer"),
            Some(format!("{}/", server.url).as_str())
        );
        assert_eq!(sent.header("Origin"), Some(server.url.as_str()));
        assert_eq!(sent.header("x-requested-with"), Some("kun-fetch"));
        assert_eq!(
            sent.header("Cookie"),
            Some("kun-patch-setting-store|state|data|kunNsfwEnable=sfw")
        );
        let body: Value = serde_json::from_slice(&sent.body).expect("the body is JSON");
        assert_eq!(body["limit"], json!(20));

        // 一个镜像都没给时是明确的错误。
        // With no mirror at all the error says so.
        assert_eq!(
            TouchGalClient::with_hosts(&[]).search("沙耶之歌", 20),
            Err("no connection".to_owned())
        );
    }

    #[test]
    fn a_blocked_mirror_falls_back_to_the_next() {
        // 第一个镜像被 Cloudflare 拦下，第二个正常。
        // The first mirror is blocked by Cloudflare, the second one works.
        let blocked = CannedServer::start(vec![Reply::status(403, "Forbidden")]);
        // 下面三种情况各用掉它的一条响应。
        // Each of the three cases below consumes one of its replies.
        let working = CannedServer::start(vec![
            Reply::ok(SAMPLE),
            Reply::ok(SAMPLE),
            Reply::ok(SAMPLE),
        ]);
        let client = TouchGalClient::with_hosts(&[&blocked.url, &working.url]);
        let entries = client
            .search("沙耶之歌", 5)
            .expect("the second mirror answers");
        assert_eq!(entries.len(), 2);
        assert_eq!((blocked.requests().len(), working.requests().len()), (1, 1));

        // 第一个镜像返回了看不懂的内容，同样换下一个。
        // The first mirror answers something unreadable: on to the next.
        let broken = CannedServer::start(vec![Reply::ok("<html>upgrading</html>")]);
        let client = TouchGalClient::with_hosts(&[&broken.url, &working.url]);
        assert_eq!(
            client
                .search("沙耶之歌", 5)
                .expect("the second mirror answers")
                .len(),
            2
        );

        // 服务器错误之后也换下一个。
        // A server error also moves on to the next.
        let failing = CannedServer::start(vec![Reply::status(502, "Bad Gateway")]);
        let client = TouchGalClient::with_hosts(&[&failing.url, &working.url]);
        assert_eq!(
            client
                .search("沙耶之歌", 5)
                .expect("the second mirror answers")
                .len(),
            2
        );

        // 默认的两个镜像。The two default mirrors.
        assert_eq!(
            TouchGalClient::new().hosts,
            ["https://www.touchgal.ink", "https://www.touchgal.top"]
        );
    }

    #[test]
    fn the_last_error_is_reported_when_no_mirror_works() {
        let first = CannedServer::start(vec![Reply::status(403, "Forbidden")]);
        let second = CannedServer::start(vec![Reply::status(500, "Internal Server Error")]);
        let client = TouchGalClient::with_hosts(&[&first.url, &second.url]);
        assert_eq!(client.search("x", 5), Err("HTTP 500".to_owned()));
        assert_eq!((first.requests().len(), second.requests().len()), (1, 1));

        // 两个都被 Cloudflare 拦下。
        // Both blocked by Cloudflare.
        let first = CannedServer::start(vec![Reply::status(403, "Forbidden")]);
        let second = CannedServer::start(vec![Reply::status(403, "Forbidden")]);
        let client = TouchGalClient::with_hosts(&[&first.url, &second.url]);
        assert_eq!(
            client.search("x", 5),
            Err("blocked by Cloudflare (403)".to_owned())
        );
    }
}
