// SPDX-License-Identifier: AGPL-3.0-only
//! VNDB 元数据及其写入游戏记录的方式。
//!
//! 已存的旧来源编号仍留在数据库中，避免改变它们对应的云存档目录，但不用于 VNDB 查询。
//!
//! VNDB metadata and how it is applied to game records.
//!
//! Legacy source IDs stay in the database to preserve their cloud save paths,
//! but are not used for VNDB lookups.

use crate::model::Game;

/// 一条游戏的 VNDB 元数据。One game's VNDB metadata.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetaEntry {
    /// VNDB 编号，如 `"v17"`。VNDB id, such as `"v17"`.
    pub id: String,
    /// 主标题（原语言或罗马字）。Main title (original language or romanized).
    pub title: String,
    /// 用户偏好语言的标题，没有就是空串。
    /// Title in the user's preferred language; empty when there is none.
    pub localized_title: String,
    /// 封面地址。Cover URL.
    pub cover_url: String,
    /// 封面的敏感程度：0 安全，1 擦边，2 露骨。
    /// How explicit the cover is: 0 safe, 1 suggestive, 2 explicit.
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

/// 判断编号是否为 `v` 加数字，供详情链接和 VNDB 刷新共用。
/// Checks for a `v` followed by digits, for detail links and VNDB refreshes.
pub(crate) fn is_vndb_id(id: &str) -> bool {
    id.strip_prefix('v').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// 有效 VNDB 编号的页面地址；其他编号（包括旧来源编号）不给链接。
/// Page URL for a valid VNDB id; other ids, including legacy ones, have no link.
pub fn page_url(id: &str) -> String {
    if is_vndb_id(id) {
        format!("https://vndb.org/{id}")
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_vndb_ids_map_to_pages() {
        assert_eq!(page_url("v17"), "https://vndb.org/v17");
        assert_eq!(page_url("v12345"), "https://vndb.org/v12345");
        for id in ["", "tg:abc123", "v", "venus", "v１７", "g12"] {
            assert!(!is_vndb_id(id), "{id:?}");
            assert_eq!(page_url(id), "", "{id:?}");
        }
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
