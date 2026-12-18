// SPDX-License-Identifier: AGPL-3.0-only
//! VNDB "kana" API 的客户端（<https://api.vndb.org/kana>）。对应 C++ 版的
//! `VndbClient.cpp`。
//!
//! 只用到一个端点 `POST /vn`：按标题搜索，或者按编号精确查询。返回值解析成
//! [`MetaEntry`]（标题、封面地址、评分、标签等）。
//!
//! VNDB 的数据遵循它自己的 Data License（非商业使用）。接口限速是 5 分钟 200 次，
//! 这里让两次请求之间至少隔 1.6 秒，批量搜索也不会超；收到 429 就等 30 秒重试一次。
//!
//! 方法都是同步的，放到后台线程调用（见 [`crate::http::run_async`]）。
//!
//! Client for the "kana" API of VNDB (<https://api.vndb.org/kana>); the
//! counterpart of `VndbClient.cpp` in the C++ version.
//!
//! Only one endpoint is used, `POST /vn`: a title search or an exact lookup
//! by id. The response is parsed into [`MetaEntry`] (title, cover URL,
//! rating, tags, ...).
//!
//! VNDB data is covered by its own Data License (non-commercial use). The
//! rate limit is 200 requests per 5 minutes; this client keeps at least 1.6
//! seconds between two requests so that a batch search stays under it, and on
//! a 429 it waits 30 seconds and retries once.
//!
//! The methods are synchronous; call them on a background thread (see
//! [`crate::http::run_async`]).

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::http::{HttpRequest, perform};
use crate::meta::MetaEntry;
use crate::{db::Database, settings};

/// 正式环境的 API 地址。The API address in production.
const API_ENDPOINT: &str = "https://api.vndb.org/kana";

/// 两次请求之间的最小间隔，远低于"5 分钟 200 次"的上限。
/// Minimum gap between two requests; far below the 200-per-5-minutes limit.
const MIN_INTERVAL: Duration = Duration::from_millis(1600);

/// 收到 429 之后等多久再重试。
/// How long to wait before retrying after a 429.
const RATE_LIMIT_RETRY: Duration = Duration::from_secs(30);

/// 单个请求的超时时间。Timeout of one request.
const TIMEOUT: Duration = Duration::from_secs(20);

/// 上一次请求发出的时刻，所有客户端共用，批量搜索时也只按这一个节奏走。
/// When the previous request was made; shared by all clients so that a batch
/// search keeps one rhythm.
static LAST_REQUEST: Mutex<Option<Instant>> = Mutex::new(None);

/// 向 VNDB 请求的字段。多出的字段只会让响应变大，界面用不上。
/// The fields requested from VNDB. Anything more would only bloat the
/// response without the UI using it.
pub const FIELDS: &str = "id,title,titles{lang,title,main,official},aliases,\
     image{url,sexual},released,rating,votecount,description,\
     developers{name},length_minutes,tags{name,rating,spoiler}";

/// 标签的最低评分，低于它的都太冷门。
/// Lowest rating a tag may have; lower ones are too obscure.
const MIN_TAG_RATING: f64 = 2.0;

/// 最多保留的标签数。Maximum number of tags kept.
const MAX_TAGS: usize = 12;

/// 连接到 VNDB 的客户端。
///
/// 连接参数（地址、令牌、标题语言）在创建时给足；需要从设置里读取时用
/// [`VndbClient::from_settings`]。
///
/// A client for VNDB.
///
/// The connection details (endpoint, token, title language) are given when it
/// is created; use [`VndbClient::from_settings`] to take them from the
/// settings.
#[derive(Clone, Debug)]
pub struct VndbClient {
    /// API 的根地址，测试时换成假服务器。
    /// Root of the API; a fake server in tests.
    endpoint: String,
    /// API 令牌，可以留空（匿名访问）。
    /// API token; may be empty (anonymous access).
    token: String,
    /// 挑选标题用的语言标签，如 `"zh-Hans"`；已经是具体语言，不会是 `"auto"`。
    /// Language tag used to pick a title, e.g. `"zh-Hans"`; always a concrete
    /// language, never `"auto"`.
    language: String,
    /// 两次请求之间的最小间隔。测试时设成 0。
    /// Minimum gap between two requests; zero in tests.
    min_interval: Duration,
    /// 收到 429 后的等待时间。测试时设成 0。
    /// Wait after a 429; zero in tests.
    rate_limit_retry: Duration,
    timeout: Duration,
}

impl VndbClient {
    /// 创建客户端。`language` 是 VNDB 的语言标签，如 `"zh-Hans"`、`"en"`。
    ///
    /// Creates the client. `language` is a VNDB language tag such as
    /// `"zh-Hans"` or `"en"`.
    pub fn new(
        endpoint: impl Into<String>,
        token: impl Into<String>,
        language: impl Into<String>,
    ) -> Self {
        Self {
            endpoint: endpoint.into(),
            token: token.into(),
            language: language.into(),
            min_interval: MIN_INTERVAL,
            rate_limit_retry: RATE_LIMIT_RETRY,
            timeout: TIMEOUT,
        }
    }

    /// 按设置创建客户端：令牌取 `vndb_token`，标题语言取 `vndb_lang`。
    ///
    /// `vndb_lang` 是 `auto` 或没设置时跟随系统语言（`zh_CN` 之类对应
    /// `zh-Hans`，见 [`crate::i18n::system_language`]）。
    ///
    /// Creates the client from the settings: the token from `vndb_token`, the
    /// title language from `vndb_lang`.
    ///
    /// When `vndb_lang` is `auto` or unset, the system language is used
    /// (`zh_CN` and the like map to `zh-Hans`; see
    /// [`crate::i18n::system_language`]).
    pub fn from_settings(db: &Database) -> Self {
        let language = settings::get(db, settings::keys::VNDB_LANG, "auto");
        let language = if language == "auto" {
            crate::i18n::system_language()
        } else {
            language
        };
        Self::new(
            API_ENDPOINT,
            settings::get(db, settings::keys::VNDB_TOKEN, ""),
            language,
        )
    }

    /// 按标题搜索，结果按 VNDB 的相关度排序。
    ///
    /// Searches by title; the results come in VNDB's relevance order.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<MetaEntry>, String> {
        let body = serde_json::json!({
            "filters": ["search", "=", query],
            "fields": FIELDS,
            "sort": "searchrank",
            "results": limit,
        })
        .to_string();
        self.results(&body)
    }

    /// 按编号精确查询（`"v17"`）。没有这个编号时得到 `Ok(None)`，和出错区分开。
    ///
    /// Looks one entry up by id (`"v17"`). A missing id yields `Ok(None)`,
    /// which is distinct from an error.
    pub fn by_id(&self, id: &str) -> Result<Option<MetaEntry>, String> {
        let body = serde_json::json!({
            "filters": ["id", "=", id],
            "fields": FIELDS,
            "sort": "searchrank",
            "results": 1,
        })
        .to_string();
        Ok(self.results(&body)?.into_iter().next())
    }

    /// 发出一个 `POST /vn` 请求并解析出全部条目。
    ///
    /// Sends one `POST /vn` request and parses all the entries.
    fn results(&self, body: &str) -> Result<Vec<MetaEntry>, String> {
        for _ in 0..2 {
            self.respect_rate_limit();
            let mut request = HttpRequest::new("POST", format!("{}/vn", self.endpoint));
            request.body = body.as_bytes().to_vec();
            request.timeout = self.timeout;
            request
                .headers
                .push(("Content-Type".to_owned(), "application/json".to_owned()));
            if !self.token.is_empty() {
                request
                    .headers
                    .push(("Authorization".to_owned(), format!("Token {}", self.token)));
            }
            let response = perform(&request);
            if response.status == 429 {
                // 文档写明的限速：等一会儿再试一次。
                // The documented throttle: wait a while and try once more.
                std::thread::sleep(self.rate_limit_retry);
                continue;
            }
            if !response.ok() {
                return Err(if response.status == 0 {
                    response.error
                } else {
                    format!(
                        "HTTP {}: {}",
                        response.status,
                        excerpt(&response.text(), 200)
                    )
                });
            }
            return parse_response(&response.body, &self.language);
        }
        Err("VNDB rate limited".to_owned())
    }

    /// 必要时睡一会儿，保证与上一次请求的间隔不小于 `min_interval`。
    ///
    /// Sleeps if needed so that the gap since the previous request is at
    /// least `min_interval`.
    fn respect_rate_limit(&self) {
        let mut last = LAST_REQUEST.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(previous) = *last {
            let idle = previous.elapsed();
            if idle < self.min_interval {
                std::thread::sleep(self.min_interval - idle);
            }
        }
        *last = Some(Instant::now());
    }
}

/// 响应体的前 `max_chars` 个字符，用在错误信息里。
/// The first `max_chars` characters of a body, for error messages.
fn excerpt(text: &str, max_chars: usize) -> String {
    text.trim().chars().take(max_chars).collect()
}

/// 解析 `POST /vn` 的响应，得到全部条目。
///
/// Parses the response of `POST /vn` into all its entries.
fn parse_response(body: &[u8], language: &str) -> Result<Vec<MetaEntry>, String> {
    let document: Value =
        serde_json::from_slice(body).map_err(|_| "unexpected VNDB response".to_owned())?;
    let results = document
        .get("results")
        .and_then(Value::as_array)
        .ok_or("unexpected VNDB response")?;
    Ok(results
        .iter()
        .map(|entry| parse_entry(entry, language))
        .collect())
}

/// 把响应里的一个条目转成 [`MetaEntry`]。字段缺失或类型不对时取零值，不报错：
/// VNDB 会调整返回的字段，界面不应该因为少一个字段就整页失败。
///
/// Turns one entry of the response into a [`MetaEntry`]. A missing field or
/// one of the wrong type becomes a zero value instead of an error: VNDB
/// changes the fields it returns, and the UI should not fail over one.
fn parse_entry(value: &Value, language: &str) -> MetaEntry {
    let image = value.get("image");
    MetaEntry {
        id: text(value, "id").to_owned(),
        title: text(value, "title").to_owned(),
        localized_title: pick_title(value.get("titles"), language),
        cover_url: image.map_or(String::new(), |image| text(image, "url").to_owned()),
        cover_sexual: image.map_or(0, |image| int_field(image, "sexual")),
        description: strip_bb_code(text(value, "description")),
        // kana 接口的评分是 0 到 100，库里存 0 到 10。
        // The kana API rates 0 to 100; the library stores 0 to 10.
        rating: number_field(value, "rating") / 10.0,
        votecount: int_field(value, "votecount"),
        released: text(value, "released").to_owned(),
        length_minutes: int_field(value, "length_minutes"),
        developer: array(value, "developers")
            .iter()
            .map(|developer| text(developer, "name"))
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        tags: pick_tags(array(value, "tags")),
    }
}

/// 在条目的全部标题里挑一个给用户看：优先是偏好语言且为官方译名的标题，其次
/// 是偏好语言的任意标题，都没有就留空，由调用方退回主标题。
///
/// Picks the title to show: the official one in the preferred language first,
/// then any title in that language; empty when there is none, and the caller
/// falls back to the main title.
fn pick_title(titles: Option<&Value>, language: &str) -> String {
    let Some(titles) = titles.and_then(Value::as_array) else {
        return String::new();
    };
    for official_only in [true, false] {
        let found = titles.iter().find(|title| {
            text(title, "lang") == language
                && (!official_only || title.get("official").and_then(Value::as_bool) == Some(true))
        });
        if let Some(found) = found {
            return text(found, "title").to_owned();
        }
    }
    String::new()
}

/// 挑出要显示的标签：去掉剧透等级大于 1 的和评分低于 [`MIN_TAG_RATING`] 的，
/// 最多 [`MAX_TAGS`] 个，保持 VNDB 给的顺序。
///
/// Picks the tags to show: drops those with a spoiler level above 1 or a
/// rating below [`MIN_TAG_RATING`], keeps at most [`MAX_TAGS`] and preserves
/// the order VNDB gave.
fn pick_tags(tags: &[Value]) -> Vec<String> {
    tags.iter()
        .filter_map(|tag| {
            let name = text(tag, "name");
            // 只有数值才参与判断：类型不对的字段不构成丢弃标签的理由（与 C++ 版一致）。
            // Only numbers count: a mistyped field is no reason to drop a
            // tag, as in the C++ version.
            if name.is_empty()
                || optional_number(tag, "spoiler").is_some_and(|spoiler| spoiler > 1.0)
                || optional_number(tag, "rating").is_some_and(|rating| rating < MIN_TAG_RATING)
            {
                return None;
            }
            Some(name.to_owned())
        })
        .take(MAX_TAGS)
        .collect()
}

/// 去掉 VNDB 简介里的 BBCode 标签，保留文字。`[url=...]` 这类标签本身被删掉，
/// 标签里的文字留下；`[spoiler]...[/spoiler]` 连内容一起删掉。
///
/// 没有 `]` 配对的 `[` 按普通字符保留。
///
/// Strips the BBCode tags from a VNDB description and keeps the text. A tag
/// such as `[url=...]` is removed while the text inside it stays;
/// `[spoiler]...[/spoiler]` goes together with its content.
///
/// A `[` without a matching `]` is kept as an ordinary character.
fn strip_bb_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find(']') else {
            // 没有配对的 `]`：这个 `[` 是普通字符，从它后面继续找。
            // No matching `]`: this `[` is an ordinary character, so keep
            // looking after it.
            out.push('[');
            rest = &rest[open + 1..];
            continue;
        };
        let tag_end = open + close;
        if rest[open + 1..tag_end].starts_with("spoiler") {
            // 找不到结束标签时，后面的内容都当作剧透丢掉（与 C++ 版一致）。
            // Without a closing tag everything after it is dropped as a
            // spoiler, as in the C++ version.
            match rest[tag_end..].find("[/spoiler]") {
                Some(end) => rest = &rest[tag_end + end + "[/spoiler]".len()..],
                None => return out,
            }
        } else {
            rest = &rest[tag_end + 1..];
        }
    }
    out.push_str(rest);
    out
}

// ------------------------------------------------------- JSON field accessors
// 都对缺失或类型不对的字段返回零值。They all return a zero value for a
// missing field or one of the wrong type.

/// 字符串字段。A string field.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// 整数字段（int 范围）。An integer field (in the range of int).
fn int_field(value: &Value, key: &str) -> i32 {
    value
        .get(key)
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// 数值字段。A numeric field.
fn number_field(value: &Value, key: &str) -> f64 {
    optional_number(value, key).unwrap_or(0.0)
}

/// 数值字段；缺失或不是数字时为 `None`。
/// A numeric field; `None` when missing or not a number.
fn optional_number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

/// 数组字段；不是数组时得到空切片。
/// An array field; an empty slice when it is not an array.
fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsupport::{CannedServer, Reply};
    use serde_json::json;

    /// 一条形似真实接口的响应。One response shaped like the real API.
    const SAMPLE: &str = r#"{"results":[{
        "id":"v17",
        "title":"Ever17 -the out of infinity-",
        "titles":[
            {"lang":"ja","title":"Ever17 -the out of infinity-","main":true,"official":true},
            {"lang":"en","title":"Ever17 -The Out of Infinity-","main":false,"official":true},
            {"lang":"zh-Hans","title":"Ever17 -时空轮回-","main":false,"official":false},
            {"lang":"zh-Hans","title":"Ever17 -无限轮回的时光-","main":false,"official":true},
            {"lang":"fr","title":"Ever17 -French fan title-","main":false,"official":false}
        ],
        "aliases":"Ever17, E17",
        "image":{"url":"https://t.vndb.org/cv/58/1758.jpg","sexual":1,"violence":0},
        "released":"2002-08-29",
        "rating":79.5,
        "votecount":6300,
        "description":"A [b]survival[/b] story. [url=https://example.jp]Official site[/url] [spoiler]the twist[/spoiler] end",
        "developers":[{"id":"p123","name":"KID"},{"id":"p456","name":"Regista"},{"id":"p789"}],
        "length_minutes":3000,
        "tags":[
            {"id":"g1","name":"Science Fiction","rating":2.9,"spoiler":0},
            {"id":"g2","name":"Plot Twist","rating":2.8,"spoiler":2},
            {"id":"g3","name":"Insomnia","rating":1.1,"spoiler":0},
            {"id":"g4","name":"Adv","rating":3.0,"spoiler":0},
            {"id":"g5","name":"Loose Tag","rating":"high","spoiler":0}
        ]
    }]}"#;

    /// 不等待的客户端，指向假服务器。
    /// A client that never waits, pointed at the fake server.
    fn client(url: &str, token: &str, language: &str) -> VndbClient {
        let mut client = VndbClient::new(format!("{url}/kana"), token, language);
        client.min_interval = Duration::ZERO;
        client.rate_limit_retry = Duration::ZERO;
        client
    }

    fn first(body: &[u8], language: &str) -> MetaEntry {
        parse_response(body, language)
            .expect("the response parses")
            .remove(0)
    }

    #[test]
    fn bbcode_is_stripped() {
        // 标签删掉，里面的文字留下。Tags go, the text inside stays.
        assert_eq!(
            strip_bb_code("[url=https://x.jp]Official site[/url]"),
            "Official site"
        );
        assert_eq!(strip_bb_code("A [b]bold[/b] word"), "A bold word");
        assert_eq!(strip_bb_code("line one[br]line two"), "line oneline two");
        // 剧透连内容一起删。A spoiler goes with its content.
        assert_eq!(
            strip_bb_code("前文 [spoiler]隐藏[/spoiler] 后文"),
            "前文  后文"
        );
        assert_eq!(strip_bb_code("[spoiler]never closed"), "");
        // 后面再没有 `]` 的 `[` 是普通字符。
        // A `[` with no `]` after it at all is an ordinary character.
        assert_eq!(strip_bb_code("10 [ not a tag"), "10 [ not a tag");
        // 后面还有 `]` 时，从 `[` 到那个 `]` 都算标签被删掉——算法就是这么简单，
        // 与 C++ 版一致。
        // When a `]` does follow, everything from the `[` to it counts as a
        // tag and goes; the algorithm is that simple, as in the C++ version.
        assert_eq!(strip_bb_code("a [b and [i]real tag[/i]"), "a real tag");
        assert_eq!(strip_bb_code("no tags at all"), "no tags at all");
        assert_eq!(strip_bb_code(""), "");
    }

    #[test]
    fn entries_are_parsed_from_the_response() {
        let entry = first(SAMPLE.as_bytes(), "zh-Hans");
        assert_eq!(entry.id, "v17");
        assert_eq!(entry.title, "Ever17 -the out of infinity-");
        // 偏好语言里有官方译名时优先用它。
        // The official title in the preferred language wins.
        assert_eq!(entry.localized_title, "Ever17 -无限轮回的时光-");
        assert_eq!(entry.display_title(), "Ever17 -无限轮回的时光-");
        assert_eq!(entry.cover_url, "https://t.vndb.org/cv/58/1758.jpg");
        assert_eq!(entry.cover_sexual, 1);
        assert_eq!(entry.description, "A survival story. Official site  end");
        assert_eq!(entry.rating, 7.95);
        assert_eq!(entry.votecount, 6300);
        assert_eq!(entry.released, "2002-08-29");
        assert_eq!(entry.length_minutes, 3000);
        // 多个开发商用逗号连起来，没有名字的跳过。
        // Developers are joined with commas; the one without a name is
        // skipped.
        assert_eq!(entry.developer, "KID, Regista");
        // 剧透的和太冷门的标签被去掉；评分不是数字的不因此被丢。
        // Spoiler and obscure tags are dropped; a non-numeric rating alone
        // does not drop a tag.
        assert_eq!(entry.tags, ["Science Fiction", "Adv", "Loose Tag"]);

        assert_eq!(
            first(SAMPLE.as_bytes(), "en").localized_title,
            "Ever17 -The Out of Infinity-"
        );
        // 只有非官方译名时用它。A non-official title is used when that is
        // all there is.
        assert_eq!(
            first(SAMPLE.as_bytes(), "fr").localized_title,
            "Ever17 -French fan title-"
        );
        // 没有该语言的标题时留空，显示时退回主标题。
        // No title in the language: empty, and the display falls back to the
        // main title.
        let none = first(SAMPLE.as_bytes(), "ko");
        assert_eq!(none.localized_title, "");
        assert_eq!(none.display_title(), "Ever17 -the out of infinity-");
    }

    #[test]
    fn tags_are_capped() {
        let tags: Vec<Value> = (0..15)
            .map(|index| json!({"name": format!("tag {index}"), "rating": 3.0, "spoiler": 0}))
            .collect();
        let kept = pick_tags(&tags);
        assert_eq!(kept.len(), MAX_TAGS);
        assert_eq!(kept[0], "tag 0");
        // 保持原顺序，只取前面的。The order stays and only the leading ones
        // are kept.
        assert_eq!(kept[11], "tag 11");
    }

    #[test]
    fn bad_responses_are_reported() {
        for body in [
            "",
            "not json",
            "[]",
            r#"{"results":5}"#,
            r#"{"results":{}}"#,
            r#"{"error":"x"}"#,
        ] {
            assert_eq!(
                parse_response(body.as_bytes(), "en"),
                Err("unexpected VNDB response".to_owned()),
                "{body:?}"
            );
        }
        // 字段缺失或类型不对的条目得到零值，而不是整份响应作废。
        // An entry with missing or mistyped fields yields zero values instead
        // of failing the whole response.
        let entries = parse_response(
            br#"{"results":[{"id":"v1","rating":"high","votecount":"many","length_minutes":2.5}]}"#,
            "en",
        )
        .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            (
                entries[0].id.as_str(),
                entries[0].rating,
                entries[0].votecount,
                entries[0].length_minutes
            ),
            ("v1", 0.0, 0, 0)
        );
        assert_eq!(
            parse_response(br#"{"results":[]}"#, "en").unwrap(),
            Vec::<MetaEntry>::new()
        );
    }

    #[test]
    fn search_posts_to_the_vn_endpoint() {
        let server = CannedServer::start(vec![Reply::ok(SAMPLE)]);
        let entries = client(&server.url, "tok", "zh-Hans")
            .search("沙耶之歌 \"quoted\"", 25)
            .expect("the search succeeds");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "v17");

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        let sent = &requests[0];
        assert_eq!(
            (sent.method.as_str(), sent.path.as_str()),
            ("POST", "/kana/vn")
        );
        assert_eq!(sent.header("Content-Type"), Some("application/json"));
        assert_eq!(sent.header("Authorization"), Some("Token tok"));
        // 请求体是合法的 JSON，引号之类的字符被正确转义。
        // The body is valid JSON and characters such as quotes are escaped
        // properly.
        let body: Value = serde_json::from_slice(&sent.body).expect("the body is JSON");
        assert_eq!(
            body["filters"],
            json!(["search", "=", "沙耶之歌 \"quoted\""])
        );
        assert_eq!(body["fields"], json!(FIELDS));
        assert_eq!(
            (body["sort"].as_str(), body["results"].as_u64()),
            (Some("searchrank"), Some(25))
        );

        // 没有令牌就不发 Authorization 头。
        // No token, no Authorization header.
        let server = CannedServer::start(vec![Reply::ok(SAMPLE)]);
        client(&server.url, "", "en")
            .search("x", 1)
            .expect("the search succeeds");
        assert_eq!(server.requests()[0].header("Authorization"), None);
    }

    #[test]
    fn by_id_queries_the_exact_id() {
        let server = CannedServer::start(vec![Reply::ok(SAMPLE), Reply::ok(r#"{"results":[]}"#)]);
        let client = client(&server.url, "", "en");
        let found = client
            .by_id("v17")
            .expect("the lookup succeeds")
            .expect("v17 is there");
        assert_eq!(found.id, "v17");
        // 查不到和出错是两回事。Not found and an error are different things.
        assert_eq!(client.by_id("v99999999"), Ok(None));

        let requests = server.requests();
        for (sent, id) in requests.iter().zip(["v17", "v99999999"]) {
            let body: Value = serde_json::from_slice(&sent.body).unwrap();
            assert_eq!(body["filters"], json!(["id", "=", id]));
            assert_eq!(body["results"], json!(1));
        }
    }

    #[test]
    fn rate_limiting_is_retried_once() {
        // 429 之后重试成功。A 429 followed by success.
        let server = CannedServer::start(vec![
            Reply::status(429, "Too Many Requests"),
            Reply::ok(SAMPLE),
        ]);
        let entries = client(&server.url, "", "en")
            .search("x", 5)
            .expect("the retry succeeds");
        assert_eq!(entries.len(), 1);
        assert_eq!(server.requests().len(), 2);

        // 一直 429：只重试一次，然后明确报错。
        // Nothing but 429s: one retry, then a clear error.
        let server = CannedServer::start(vec![
            Reply::status(429, "Too Many Requests"),
            Reply::status(429, "Too Many Requests"),
            Reply::ok(SAMPLE),
        ]);
        assert_eq!(
            client(&server.url, "", "en").search("x", 5),
            Err("VNDB rate limited".to_owned())
        );
        assert_eq!(server.requests().len(), 2, "there is no third attempt");
    }

    #[test]
    fn http_errors_carry_status_and_body() {
        let server = CannedServer::start(vec![
            Reply::status(500, "Internal Server Error")
                .with_body(r#"{"jsonrq":"POST /vn","error":"oops"}"#),
        ]);
        assert_eq!(
            client(&server.url, "", "en").search("x", 5),
            Err(r#"HTTP 500: {"jsonrq":"POST /vn","error":"oops"}"#.to_owned())
        );
        // 连不上时错误就是传输层的原因。
        // When the server cannot be reached, the error is the transport's.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let offline = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let error = client(&offline, "", "en").search("x", 5).unwrap_err();
        assert!(!error.is_empty() && !error.starts_with("HTTP"), "{error}");
    }

    #[test]
    fn requests_keep_the_minimum_interval() {
        let server = CannedServer::start(vec![
            Reply::ok(r#"{"results":[]}"#),
            Reply::ok(r#"{"results":[]}"#),
        ]);
        let mut client = client(&server.url, "", "en");
        client.min_interval = Duration::from_millis(120);
        let started = Instant::now();
        client.search("a", 1).unwrap();
        client.search("b", 1).unwrap();
        // 第一次请求可能正好接在别的测试的请求后面，所以只断言两次之间确实等了。
        // The first request may follow one made by another test, so only
        // assert that the gap between the two was really kept.
        assert!(
            started.elapsed() >= client.min_interval,
            "{:?}",
            started.elapsed()
        );
    }
}
