// SPDX-License-Identifier: AGPL-3.0-only
//! 游戏库的数据模型。
//!
//! 这里的结构体与 C++ 版 `library/cpp/Database.hpp` 中的 `Game` / `Session` /
//! `SyncEntry` 一一对应：字段名相同（只是改成了 snake_case），类型和默认值也相同。
//! 两个实现读写的是同一组表、同一套取值，对照排错时可以直接按字段名去找。
//!
//! `status` 和 `engine` 在数据库里是整数列，这里同样保留为整数而不直接用枚举，
//! 因为旧数据或手工修改过的库可能出现枚举之外的值。需要枚举时用
//! [`Game::status_kind`] / [`Game::engine_kind`] 换取，无法识别的值得到 `None`，
//! 由调用方当作"未设置"处理。
//!
//! Data model of the game library.
//!
//! The structs mirror `Game` / `Session` / `SyncEntry` of the C++ version in
//! `library/cpp/Database.hpp`: same fields (in snake_case), same types and same
//! defaults. Both implementations read and write the same tables with the same
//! value ranges, so a value can be looked up by field name when comparing them.
//!
//! `status` and `engine` are integer columns in the database and stay integers
//! here instead of becoming enums, because old rows or manually edited
//! databases may contain values outside the enum. Use
//! [`Game::status_kind`] / [`Game::engine_kind`] to get the enum; an unknown
//! value yields `None` and callers treat it as "unset".

/// 游玩状态，对应 `games.status` 列。数值必须与 C++ 版的 `GameStatus` 一致。
/// Play status, stored in the `games.status` column. The values must match
/// `GameStatus` of the C++ version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameStatus {
    /// 未开始 / Not started yet.
    NotStarted = 0,
    /// 在玩 / Currently playing.
    Playing = 1,
    /// 通关 / Finished.
    Finished = 2,
    /// 搁置 / On hold.
    OnHold = 3,
}

impl GameStatus {
    /// 把数据库里的整数还原成枚举；不在 0..=3 之内时返回 `None`。
    /// Converts the integer stored in the database back to the enum; `None`
    /// when it is outside 0..=3.
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::NotStarted),
            1 => Some(Self::Playing),
            2 => Some(Self::Finished),
            3 => Some(Self::OnHold),
            _ => None,
        }
    }

    /// 枚举转回数据库使用的整数。
    /// Converts the enum back to the integer used by the database.
    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

/// 用来运行游戏的引擎，对应 `games.engine` 列。
/// Engine used to run a game, stored in the `games.engine` column.
///
/// 列里还可能出现 `-1`（自动检测），那个值不属于这个枚举，见 [`Game::engine`]。
/// The column can also hold `-1` (auto-detect); that value is not part of this
/// enum, see [`Game::engine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameEngine {
    /// KiriKiri（krkr2），由 `kirisame` 播放器运行。
    /// KiriKiri (krkr2), run by the `kirisame` player.
    Kiri = 0,
    /// ONScripter，由 `onsyuri` 运行。
    /// ONScripter, run by `onsyuri`.
    Ons = 1,
}

impl GameEngine {
    /// 把数据库里的整数还原成枚举；`-1`（自动检测）和其它值返回 `None`。
    /// Converts the integer stored in the database back to the enum; `-1`
    /// (auto-detect) and any other value yield `None`.
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Kiri),
            1 => Some(Self::Ons),
            _ => None,
        }
    }

    /// 枚举转回数据库使用的整数。
    /// Converts the enum back to the integer used by the database.
    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

/// 游戏库里的一个游戏，对应 `games` 表的一行。
/// One game of the library, i.e. one row of the `games` table.
#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    /// 行 id；新加入库之前为 0。
    /// Row id; 0 until the game has been added to the library.
    pub id: i64,
    /// 游戏目录或 `.xp3` 文件的绝对路径，在库里唯一。
    /// Absolute path of the game folder or `.xp3` file; unique in the library.
    pub path: String,
    /// 库里显示的名称（通常取自 VNDB 的当前语言标题）。
    /// Name shown in the library (usually the VNDB title in the chosen language).
    pub name: String,
    /// 原始名称（入库时从路径推出来的文件名）。
    /// Original name (derived from the file name of the path when added).
    pub original_name: String,
    /// VNDB 编号，如 `"v17"`；没有匹配时为空串。
    /// VNDB id such as `"v17"`; empty when not matched.
    pub vndb_id: String,
    /// 本地封面文件的路径；没有封面时为空串。
    /// Path of the local cover file; empty when there is none.
    pub cover_path: String,
    /// 封面的来源地址，有了它封面丢失后可以重新下载。
    /// Source URL of the cover, used to download it again if it goes missing.
    pub cover_url: String,
    /// 简介。Description.
    pub description: String,
    /// VNDB 评分，0 到 10。VNDB rating, 0 to 10.
    pub rating: f64,
    /// 评分人数。Number of votes behind the rating.
    pub votecount: i32,
    /// 开发商。Developer.
    pub developer: String,
    /// 发售日期，格式 `"2004-04-28"`。
    /// Release date, formatted as `"2004-04-28"`.
    pub released: String,
    /// VNDB 推定时长（分钟）。Estimated length in minutes (VNDB).
    pub length_minutes: i32,
    /// 标签列表，存成 JSON 字符串数组，如 `["剧情", "泣"]`。
    /// Tag list stored as a JSON array of strings, e.g. `["Drama", "Nakige"]`.
    pub tags_json: String,
    /// 游玩状态，取值见 [`GameStatus`]。
    /// Play status, see [`GameStatus`] for the values.
    pub status: i32,
    /// 入库时间（Unix 秒）。When the game was added (Unix seconds).
    pub added_at: i64,
    /// 上次游玩时间（Unix 秒），没玩过为 0。
    /// When the game was last played (Unix seconds); 0 if never.
    pub last_played: i64,
    /// 累计游玩秒数。Total seconds played.
    pub total_seconds: i64,
    /// 启动窗口宽度（像素）。刚入库时为 0，表示启动时使用设置里的默认窗口尺寸。
    /// Window width at launch, in pixels. 0 for a freshly added game, which
    /// means "use the default window size from the settings at launch".
    pub win_w: i32,
    /// 启动窗口高度（像素）。含义同 [`Game::win_w`]。
    /// Window height at launch, in pixels; same meaning as [`Game::win_w`].
    pub win_h: i32,
    /// 是否全屏启动，0 为否。Launch fullscreen; 0 means no.
    pub fullscreen: i32,
    /// 启动引擎：`-1` 自动检测，`0` KiriKiri，`1` ONS。
    /// Engine used for launching: `-1` auto-detect, `0` KiriKiri, `1` ONS.
    pub engine: i32,
    /// 存档同步范围，逗号或换行分隔的通配符；空串表示使用默认范围。
    /// Save sync scope: globs separated by commas or newlines; empty means the
    /// default scope.
    pub save_patterns: String,
}

impl Default for Game {
    /// 与 C++ 版 `Game{}` 的默认值一致：窗口 1280×720，引擎自动检测，其余为零值。
    /// Matches the defaults of `Game{}` in the C++ version: a 1280×720 window,
    /// auto-detected engine, everything else zero.
    fn default() -> Self {
        Self {
            id: 0,
            path: String::new(),
            name: String::new(),
            original_name: String::new(),
            vndb_id: String::new(),
            cover_path: String::new(),
            cover_url: String::new(),
            description: String::new(),
            rating: 0.0,
            votecount: 0,
            developer: String::new(),
            released: String::new(),
            length_minutes: 0,
            tags_json: String::new(),
            status: GameStatus::NotStarted.as_i32(),
            added_at: 0,
            last_played: 0,
            total_seconds: 0,
            win_w: 1280,
            win_h: 720,
            fullscreen: 0,
            engine: -1,
            save_patterns: String::new(),
        }
    }
}

impl Game {
    /// 把 `status` 列还原成枚举；无法识别的值返回 `None`。
    /// Turns the `status` column into the enum; `None` when unrecognized.
    pub fn status_kind(&self) -> Option<GameStatus> {
        GameStatus::from_i32(self.status)
    }

    /// 把 `engine` 列还原成枚举；`-1`（自动检测）和其它值返回 `None`。
    /// Turns the `engine` column into the enum; `None` for `-1`
    /// (auto-detect) and other values.
    pub fn engine_kind(&self) -> Option<GameEngine> {
        GameEngine::from_i32(self.engine)
    }
}

/// 一次游玩记录，对应 `sessions` 表的一行。
/// One play session, i.e. one row of the `sessions` table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// 行 id。Row id.
    pub id: i64,
    /// 所属游戏的 id。Owning game id.
    pub game_id: i64,
    /// 开始时间（Unix 秒）。Start time (Unix seconds).
    pub started_at: i64,
    /// 结束时间（Unix 秒）；0 表示这一局还没结束。
    /// End time (Unix seconds); 0 while the session is still running.
    pub ended_at: i64,
    /// 本局时长（秒），运行期间由心跳不断更新。
    /// Length of the session in seconds; kept up to date by a heartbeat while
    /// the game runs.
    pub seconds: i64,
}

/// 一个存档同步条目，对应 `sync_state` 表的一行。
/// One save-sync record, i.e. one row of the `sync_state` table.
///
/// 表是按"一个文件一行"设计的。现在的同步把存档打包成一个 `saves.tar` 再上传，
/// 所以每个游戏通常只留一条记录，每次上传或下载成功后整组替换（见 `sync.rs`）。
/// The table was designed as one row per file. Syncing now packs the saves into
/// a single `saves.tar`, so each game usually keeps one record, replaced as a
/// whole after every successful upload or download (see `sync.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncEntry {
    /// 相对游戏目录的路径。Path relative to the game folder.
    pub rel_path: String,
    /// 本地文件的修改时间（Unix 秒）。Local modification time (Unix seconds).
    pub local_mtime: i64,
    /// 远端文件的修改时间（Unix 秒）。Remote modification time (Unix seconds).
    pub remote_mtime: i64,
    /// 文件大小（字节）。File size in bytes.
    pub size: i64,
}

/// 游戏列表的排序方式。界面上下拉框的顺序就是 [`SortKey::ALL`] 的顺序。
/// Sort order of the game list. The order of [`SortKey::ALL`] is the order of
/// the entries in the drop-down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    /// 最近游玩优先，其次按入库时间。Recently played first, then newest added.
    Recent,
    /// 按入库时间，新的在前。Date added, newest first.
    Added,
    /// 按名称，不分大小写。Name, case-insensitive.
    Name,
    /// 按评分，其次按评分人数。Rating, then number of votes.
    Rating,
    /// 按累计游玩时长。Total playtime.
    Time,
}

impl SortKey {
    /// 下拉框里的全部选项，顺序即显示顺序。
    /// All options of the drop-down, in display order.
    pub const ALL: [SortKey; 5] = [
        SortKey::Recent,
        SortKey::Added,
        SortKey::Name,
        SortKey::Rating,
        SortKey::Time,
    ];

    /// 存在设置和 C++ 版里使用的内部名称。
    /// Internal name shared with the settings and the C++ version.
    pub fn as_str(self) -> &'static str {
        match self {
            SortKey::Recent => "recent",
            SortKey::Added => "added",
            SortKey::Name => "name",
            SortKey::Rating => "rating",
            SortKey::Time => "time",
        }
    }

    /// 从内部名称还原；无法识别时退回 [`SortKey::Recent`]（与 C++ 版一致）。
    /// Parses the internal name; falls back to [`SortKey::Recent`] when
    /// unrecognized (same as the C++ version).
    pub fn parse(name: &str) -> Self {
        match name {
            "added" => SortKey::Added,
            "name" => SortKey::Name,
            "rating" => SortKey::Rating,
            "time" => SortKey::Time,
            _ => SortKey::Recent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_cpp_struct() {
        // 默认值必须与 C++ 的 Game{} 相同，否则"新游戏"在两个实现里表现不一样。
        // The defaults must equal those of `Game{}` in C++, otherwise a new
        // game behaves differently in the two implementations.
        let g = Game::default();
        assert_eq!(
            (g.id, g.win_w, g.win_h, g.engine, g.status),
            (0, 1280, 720, -1, 0)
        );
        assert!(g.path.is_empty() && g.tags_json.is_empty());
    }

    #[test]
    fn status_round_trip() {
        for raw in 0..=3 {
            assert_eq!(GameStatus::from_i32(raw).unwrap().as_i32(), raw);
        }
        assert!(GameStatus::from_i32(-1).is_none());
        assert!(GameStatus::from_i32(4).is_none());
    }

    #[test]
    fn engine_values_exclude_auto_detect() {
        assert_eq!(GameEngine::from_i32(0), Some(GameEngine::Kiri));
        assert_eq!(GameEngine::from_i32(1), Some(GameEngine::Ons));
        // -1 表示自动检测，不属于枚举。-1 means auto-detect, not an engine.
        assert_eq!(GameEngine::from_i32(-1), None);
        assert!(Game::default().engine_kind().is_none());
    }

    #[test]
    fn sort_key_names_match_the_cpp_strings() {
        for key in SortKey::ALL {
            assert_eq!(SortKey::parse(key.as_str()), key);
        }
        assert_eq!(SortKey::parse("anything-else"), SortKey::Recent);
    }
}
