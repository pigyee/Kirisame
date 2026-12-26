// SPDX-License-Identifier: AGPL-3.0-only
//! 元数据的统一入口。VNDB 和 TouchGal 两个来源共用一种条目结构 [`MetaEntry`]，
//! [`search`] 按设置里的 `meta_source` 决定去哪儿搜。对应 C++ 版的 `MetaSource.cpp`。
//!
//! `MetaEntry` 对应 C++ 的 `VndbEntry`（定义在 `VndbClient.hpp`）。C++ 里 TouchGal 的
//! 条目也用那个结构体，所以名字里带着 Vndb；这里改成中性的名字。
//!
//! 条目的 `id` 带着来源信息：VNDB 是 `v17`，TouchGal 是 `tg:<unique_id>`。界面层只认
//! `MetaEntry`，不需要知道它从哪儿来。
//!
//! Single entry point for metadata. VNDB and TouchGal share one entry type,
//! [`MetaEntry`], and [`search`] picks the source from the `meta_source`
//! setting; the counterpart of `MetaSource.cpp` in the C++ version.
//!
//! `MetaEntry` corresponds to `VndbEntry` (defined in `VndbClient.hpp`). The
//! C++ version uses that struct for TouchGal entries too, hence the name;
//! this one is called something neutral instead.
//!
//! The `id` tells the source: `v17` for VNDB, `tg:<unique_id>` for TouchGal.
//! The UI only knows `MetaEntry` and does not need to know where it came
//! from.

use crate::model::Game;
use crate::{db::Database, settings, touchgal::TouchGalClient, vndb::VndbClient};

/// 元数据的来源。Where the metadata comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// VNDB（<https://vndb.org>）。
    Vndb,
    /// TouchGal（<https://www.touchgal.ink>）。
    TouchGal,
}

impl Source {
    /// 解析设置里的取值。只有 `"touchgal"` 表示 TouchGal，其余一律按 VNDB 处理，
    /// 这样旧设置或拼错的值不会让搜索失效。
    ///
    /// Parses the value of the setting. Only `"touchgal"` means TouchGal;
    /// everything else is VNDB, so that an old or mistyped setting cannot
    /// break searching.
    pub fn parse(setting: &str) -> Self {
        if setting == "touchgal" {
            Self::TouchGal
        } else {
            Self::Vndb
        }
    }

    /// 写回设置时用的字符串。The string stored in the setting.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vndb => "vndb",
            Self::TouchGal => "touchgal",
        }
    }
}

/// 一条元数据：一个游戏在 VNDB 或 TouchGal 上的资料。
///
/// Metadata of one game as found on VNDB or TouchGal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetaEntry {
    /// 来源里的编号：VNDB 是 `"v17"`，TouchGal 是 `"tg:<unique_id>"`。
    /// Id at the source: `"v17"` on VNDB, `"tg:<unique_id>"` on TouchGal.
    pub id: String,
    /// 主标题（原语言或罗马字）。Main title (original language or romanized).
    pub title: String,
    /// 用户偏好语言的标题，没有就是空串。
    /// Title in the user's preferred language; empty when there is none.
    pub localized_title: String,
    /// 封面地址。Cover URL.
    pub cover_url: String,
    /// 封面的敏感程度：0 安全，1 擦边，2 露骨。TouchGal 的条目恒为 0。
    /// How explicit the cover is: 0 safe, 1 suggestive, 2 explicit. Always 0
    /// for TouchGal entries.
    pub cover_sexual: i32,
    /// 简介（已去掉标记）。Description, with markup stripped.
    pub description: String,
    /// 评分，0 到 10。Rating, 0 to 10.
    pub rating: f64,
    /// 评分人数。Number of votes behind the rating.
    pub votecount: i32,
    /// 开发商，多个用逗号分隔。Developers, separated by commas.
    pub developer: String,
    /// 发售日期，`"2004-04-28"`。Release date, `"2004-04-28"`.
    pub released: String,
    /// 推定时长（分钟）。Estimated length in minutes.
    pub length_minutes: i32,
    /// 标签。Tags.
    pub tags: Vec<String>,
}

impl MetaEntry {
    /// 给用户看的标题：有偏好语言的标题就用它，否则用主标题。
    ///
    /// The title to show: the localized one when there is one, else the main
    /// one.
    pub fn display_title(&self) -> &str {
        if self.localized_title.is_empty() {
            &self.title
        } else {
            &self.localized_title
        }
    }

    /// 这个条目来自哪个来源；编号认不出来时为 `None`。
    ///
    /// Which source the entry came from; `None` for an unrecognized id.
    pub fn source(&self) -> Option<Source> {
        if self.id.starts_with("tg:") {
            Some(Source::TouchGal)
        } else if self.id.starts_with('v')
            && self.id[1..].bytes().all(|byte| byte.is_ascii_digit())
            && self.id.len() > 1
        {
            Some(Source::Vndb)
        } else {
            None
        }
    }

    /// 条目在来源网站上的页面地址；认不出来源时为空串。
    ///
    /// Address of the entry's page at its source; empty for an unknown
    /// source.
    pub fn page_url(&self) -> String {
        page_url(&self.id)
    }

    /// 是否允许下载封面：有地址，而且设置了隐藏敏感封面时它不能是擦边或露骨的。
    ///
    /// Whether the cover may be downloaded: there is a URL, and when hiding
    /// sensitive covers is on it must not be suggestive or explicit.
    pub fn cover_allowed(&self, hide_nsfw: bool) -> bool {
        !self.cover_url.is_empty() && !(hide_nsfw && self.cover_sexual >= 1)
    }

    /// 把条目的资料写进游戏记录。名称只在有可显示的标题时才覆盖；封面的下载和
    /// 入库不在这里做，见 `cover.rs`。
    ///
    /// Writes the entry's data into a game record. The name is only replaced
    /// when there is a title to show; downloading and storing the cover is
    /// not done here, see `cover.rs`.
    pub fn apply_to(&self, game: &mut Game) {
        let title = self.display_title();
        if !title.is_empty() {
            game.name = title.to_owned();
        }
        game.original_name = self.title.clone();
        game.vndb_id = self.id.clone();
        // 记下来源地址：封面文件丢了或者缓存被清掉之后可以重新下载。
        // Keep the source URL so that the cover can be downloaded again when
        // the file is lost or the cache is cleared.
        game.cover_url = self.cover_url.clone();
        game.description = self.description.clone();
        game.rating = self.rating;
        game.votecount = self.votecount;
        game.developer = self.developer.clone();
        game.released = self.released.clone();
        game.length_minutes = self.length_minutes;
        game.tags_json = serde_json::to_string(&self.tags).unwrap_or_default();
    }
}

/// 编号对应的页面地址。VNDB 的 `"v17"` 对应 `https://vndb.org/v17`，TouchGal 的
/// `"tg:<unique_id>"` 对应它的游戏页；别的编号得到空串。
///
/// 游戏记录里的 `vndb_id` 列也存的是 TouchGal 的编号，所以详情页"在网站上打开"直接
/// 用这个函数。
///
/// The page address for an id: `"v17"` (VNDB) maps to `https://vndb.org/v17`,
/// `"tg:<unique_id>"` (TouchGal) to its game page; any other id yields an
/// empty string.
///
/// The `vndb_id` column of a game holds TouchGal ids too, so the detail
/// page's "open on the website" calls this function directly.
pub fn page_url(id: &str) -> String {
    if let Some(unique_id) = id.strip_prefix("tg:") {
        if unique_id.is_empty() {
            return String::new();
        }
        return format!("https://www.touchgal.ink/galgame/{unique_id}");
    }
    if id.starts_with('v') {
        return format!("https://vndb.org/{id}");
    }
    String::new()
}

/// 设置里的来源。读不到设置时按 VNDB。
/// The source from the settings; VNDB when it cannot be read.
pub fn current(db: &Database) -> Source {
    Source::parse(&settings::get(db, settings::keys::META_SOURCE, "vndb"))
}

/// 按标题搜索，来源取自设置。同步函数，放到后台线程调用。
///
/// Searches by title using the source from the settings. Synchronous; call
/// it on a background thread.
pub fn search(db: &Database, query: &str, limit: usize) -> Result<Vec<MetaEntry>, String> {
    search_from(current(db), db, query, limit)
}

/// 按设置里的来源建好的一次搜索。客户端在借数据库的时候建好（token、标题语言都在
/// 里面），之后 [`Searcher::search`] 联网时不用再碰数据库，可以整个搬到后台线程。
///
/// One search with its client built from the source in the settings. The
/// client is built while the database is borrowed (token and title language
/// are in there); [`Searcher::search`] then needs no database while it is on
/// the network, so the whole searcher can move to a background thread.
pub enum Searcher {
    Vndb(VndbClient),
    TouchGal(TouchGalClient),
}

impl Searcher {
    /// 按 `source` 建客户端。Builds the client for `source`.
    pub fn new(source: Source, db: &Database) -> Self {
        match source {
            Source::Vndb => Self::Vndb(VndbClient::from_settings(db)),
            Source::TouchGal => Self::TouchGal(TouchGalClient::new()),
        }
    }

    /// 按标题搜索，最多 `limit` 条。同步函数，放到后台线程调用。
    ///
    /// Searches by title, at most `limit` entries. Synchronous; call it on a
    /// background thread.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<MetaEntry>, String> {
        match self {
            Self::Vndb(client) => client.search(query, limit),
            Self::TouchGal(client) => client.search(query, limit),
        }
    }
}

/// 用指定的来源搜索。[`search`] 的可测试形式。
///
/// Searches with a given source. The testable form of [`search`].
pub fn search_from(
    source: Source,
    db: &Database,
    query: &str,
    limit: usize,
) -> Result<Vec<MetaEntry>, String> {
    Searcher::new(source, db).search(query, limit)
}

/// 按 VNDB 编号精确查询。同步函数，放到后台线程调用。
///
/// Looks one entry up by its VNDB id. Synchronous; call it on a background
/// thread.
pub fn vndb_by_id(db: &Database, id: &str) -> Result<Option<MetaEntry>, String> {
    VndbClient::from_settings(db).by_id(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn the_setting_only_knows_two_sources() {
        assert_eq!(Source::parse("vndb"), Source::Vndb);
        assert_eq!(Source::parse("touchgal"), Source::TouchGal);
        // 空、拼错、大小写不同都退回 VNDB。
        // Empty, mistyped or differently cased values fall back to VNDB.
        for setting in ["", "vn", "TouchGal", "touchgal "] {
            assert_eq!(Source::parse(setting), Source::Vndb, "{setting:?}");
        }
        for source in [Source::Vndb, Source::TouchGal] {
            assert_eq!(Source::parse(source.as_str()), source);
        }
    }

    #[test]
    fn the_source_comes_from_the_database() {
        let database = db::Database::open_in_memory().unwrap();
        assert_eq!(current(&database), Source::Vndb);
        settings::set(&database, settings::keys::META_SOURCE, "touchgal").unwrap();
        assert_eq!(current(&database), Source::TouchGal);
        settings::set(&database, settings::keys::META_SOURCE, "nonsense").unwrap();
        assert_eq!(current(&database), Source::Vndb);
    }

    #[test]
    fn ids_map_to_pages() {
        assert_eq!(page_url("v17"), "https://vndb.org/v17");
        assert_eq!(page_url("v12345"), "https://vndb.org/v12345");
        assert_eq!(
            page_url("tg:abc123"),
            "https://www.touchgal.ink/galgame/abc123"
        );
        // 没有编号、认不出的编号都得到空串，界面据此隐藏"在网站上打开"。
        // No id or an unknown one yields an empty string, and the UI hides
        // "open on the website" accordingly.
        assert_eq!(page_url(""), "");
        assert_eq!(page_url("tg:"), "");
        assert_eq!(page_url("g12"), "");
    }

    #[test]
    fn the_source_is_told_from_the_id() {
        assert_eq!(
            MetaEntry {
                id: "v17".into(),
                ..Default::default()
            }
            .source(),
            Some(Source::Vndb)
        );
        assert_eq!(
            MetaEntry {
                id: "tg:abc".into(),
                ..Default::default()
            }
            .source(),
            Some(Source::TouchGal)
        );
        // "v" 后面不全是数字的不算 VNDB 编号。
        // Anything after the "v" that is not all digits is no VNDB id.
        assert_eq!(
            MetaEntry {
                id: "venus".into(),
                ..Default::default()
            }
            .source(),
            None
        );
        assert_eq!(
            MetaEntry {
                id: "v".into(),
                ..Default::default()
            }
            .source(),
            None
        );
        assert_eq!(MetaEntry::default().source(), None);
    }

    #[test]
    fn sensitive_covers_can_be_hidden() {
        let mut entry = MetaEntry::default();
        // 没有地址就没有封面可下。No URL, nothing to download.
        assert!(!entry.cover_allowed(false));
        entry.cover_url = "https://t.vndb.org/cv/1/2.jpg".into();
        assert!(entry.cover_allowed(false));
        assert!(entry.cover_allowed(true));
        entry.cover_sexual = 1;
        assert!(entry.cover_allowed(false));
        assert!(!entry.cover_allowed(true));
        entry.cover_sexual = 2;
        assert!(!entry.cover_allowed(true));
    }

    #[test]
    fn entries_are_written_into_games() {
        let mut game = Game {
            id: 7,
            path: "/games/saya".into(),
            status: crate::model::GameStatus::Playing.as_i32(),
            ..Default::default()
        };
        let entry = MetaEntry {
            id: "v17".into(),
            title: "Ever17 -the out of infinity-".into(),
            localized_title: "Ever17 -无限轮回的时光-".into(),
            cover_url: "https://t.vndb.org/cv/58/1758.jpg".into(),
            description: "A survival story.".into(),
            rating: 7.95,
            votecount: 6300,
            developer: "KID, Regista".into(),
            released: "2002-08-29".into(),
            length_minutes: 3000,
            tags: vec!["Science Fiction".into(), "Adv".into()],
            ..Default::default()
        };
        entry.apply_to(&mut game);
        assert_eq!(game.name, "Ever17 -无限轮回的时光-");
        assert_eq!(game.original_name, "Ever17 -the out of infinity-");
        assert_eq!(game.vndb_id, "v17");
        assert_eq!(game.cover_url, "https://t.vndb.org/cv/58/1758.jpg");
        assert_eq!(game.description, "A survival story.");
        assert_eq!(game.rating, 7.95);
        assert_eq!(game.votecount, 6300);
        assert_eq!(game.developer, "KID, Regista");
        assert_eq!(game.released, "2002-08-29");
        assert_eq!(game.length_minutes, 3000);
        assert_eq!(game.tags_json, r#"["Science Fiction","Adv"]"#);
        // 和条目无关的字段原样保留：状态、路径、已有的本地封面。
        // Fields that are not the entry's business stay as they were: the
        // status, the path, an existing local cover.
        assert_eq!(game.status, crate::model::GameStatus::Playing.as_i32());
        assert_eq!(game.path, "/games/saya");
        assert_eq!(game.cover_path, "");

        // 没有任何标题时不覆盖已有的名称，标签写成空的 JSON 数组。
        // Without any title the existing name stays; the tags become an
        // empty JSON array.
        let mut game = Game {
            name: "从路径来的名字".into(),
            ..Default::default()
        };
        MetaEntry::default().apply_to(&mut game);
        assert_eq!(game.name, "从路径来的名字");
        assert_eq!(game.tags_json, "[]");
    }
}
