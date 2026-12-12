// SPDX-License-Identifier: AGPL-3.0-only
//! 设置项：`settings` 表的键名和几个带格式的取值的读写。
//!
//! 设置以"键 → 字符串"的形式存在数据库里，键名与 C++ 版 `Settings.hpp` 的 `keys`
//! 命名空间相同。这里只有普通函数，第一个参数传数据库句柄，而不是 C++ 那样的全局
//! 单例——数据从哪来一目了然，测试也不用碰全局状态。
//!
//! Settings: the keys of the `settings` table and the readers/writers for the
//! values that have a format of their own.
//!
//! Settings are stored in the database as "key → string" with the same key
//! names as the `keys` namespace of `Settings.hpp` in the C++ version. These
//! are plain functions taking the database handle as their first argument
//! instead of a global singleton: where the data comes from is explicit, and
//! tests need no global state.

use crate::db::{Database, Result};

/// 设置键。每个常量的注释说明取值的格式。
/// Setting keys. The comment of each constant describes the value format.
pub mod keys {
    /// 主题：`"system"`、`"light"` 或 `"dark"`。
    /// Theme: `"system"`, `"light"` or `"dark"`.
    pub const THEME: &str = "theme";
    /// VNDB 的 API 令牌，可为空。VNDB API token, may be empty.
    pub const VNDB_TOKEN: &str = "vndb_token";
    /// VNDB 标题语言：`""`、`"auto"`、`"zh-Hans"`、`"zh"`、`"ja"` 或 `"en"`。
    /// VNDB title language: `""`, `"auto"`, `"zh-Hans"`, `"zh"`, `"ja"` or `"en"`.
    pub const VNDB_LANG: &str = "vndb_lang";
    /// 是否隐藏敏感封面，存 `"1"` / `"0"`。
    /// Whether sensitive covers are hidden, stored as `"1"` / `"0"`.
    pub const VNDB_NSFW_HIDE: &str = "vndb_nsfw_hide";
    /// WebDAV 服务器地址。WebDAV server URL.
    pub const WEBDAV_URL: &str = "webdav_url";
    /// WebDAV 用户名。WebDAV user name.
    pub const WEBDAV_USER: &str = "webdav_user";
    /// WebDAV 密码或应用密码。WebDAV password or app password.
    pub const WEBDAV_PASS: &str = "webdav_pass";
    /// WebDAV 远端目录名，默认 [`super::DEFAULT_WEBDAV_BASE`]。
    /// WebDAV remote folder, [`super::DEFAULT_WEBDAV_BASE`] by default.
    pub const WEBDAV_BASE: &str = "webdav_base";
    /// 游戏退出后是否自动上传存档，存 `"1"` / `"0"`。
    /// Whether saves are uploaded after a game exits, stored as `"1"` / `"0"`.
    pub const AUTO_UPLOAD_ON_EXIT: &str = "auto_upload_exit";
    /// 默认窗口尺寸，格式 `"1280x720"`。
    /// Default window size, formatted `"1280x720"`.
    pub const DEFAULT_SIZE: &str = "default_size";
    /// 新游戏是否默认全屏启动，存 `"1"` / `"0"`。
    /// Whether new games launch fullscreen by default, stored as `"1"` / `"0"`.
    pub const DEFAULT_FULLSCREEN: &str = "default_fullscreen";
    /// 元数据来源：`"vndb"` 或 `"touchgal"`。
    /// Metadata source: `"vndb"` or `"touchgal"`.
    pub const META_SOURCE: &str = "meta_source";
}

/// 远端目录的默认值。The default remote folder.
pub const DEFAULT_WEBDAV_BASE: &str = "kirisame-saves";

/// 默认窗口尺寸（宽，高）。The default window size (width, height).
pub const DEFAULT_WINDOW_SIZE: (i32, i32) = (1280, 720);

/// 读一个设置；键不存在时得到 `default`。
///
/// 数据库出错时不会向上抛，而是把错误打到 stderr 并返回 `default`：读不到一个设置
/// 不应该让整个界面起不来。
///
/// Reads a setting; `default` when the key does not exist.
///
/// A database error is not propagated. It is printed to stderr and `default`
/// is returned instead: not being able to read one setting should not keep the
/// whole UI from starting.
pub fn get(db: &Database, key: &str, default: &str) -> String {
    match db.setting(key, default) {
        Ok(value) => value,
        Err(err) => {
            eprintln!("Kirisame-Library: read setting {key}: {err}");
            default.to_owned()
        }
    }
}

/// 写一个设置。Writes a setting.
pub fn set(db: &Database, key: &str, value: &str) -> Result<()> {
    db.set_setting(key, value)
}

/// 读布尔设置；键不存在时得到 `default`。
/// Reads a boolean setting; `default` when the key does not exist.
pub fn get_bool(db: &Database, key: &str, default: bool) -> bool {
    match db.setting_bool(key, default) {
        Ok(value) => value,
        Err(err) => {
            eprintln!("Kirisame-Library: read setting {key}: {err}");
            default
        }
    }
}

/// 写布尔设置。Writes a boolean setting.
pub fn set_bool(db: &Database, key: &str, value: bool) -> Result<()> {
    db.set_setting_bool(key, value)
}

/// WebDAV 远端目录，永远非空。
///
/// 首尾的 `/` 和空格会被去掉，去掉后什么都不剩时用默认值。
///
/// The WebDAV remote folder, never empty.
///
/// Leading and trailing `/` and spaces are stripped; if nothing is left, the
/// default is used.
pub fn webdav_base(db: &Database) -> String {
    let value = get(db, keys::WEBDAV_BASE, DEFAULT_WEBDAV_BASE);
    let trimmed = value.trim_matches(|c| c == '/' || c == ' ');
    if trimmed.is_empty() {
        DEFAULT_WEBDAV_BASE.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// 解析 `"宽x高"` 形式的窗口尺寸。比 320×240 还小的值视为无效，返回 `None`
/// （与 C++ 版的下限一致）。
///
/// Parses a window size written as `"WIDTHxHEIGHT"`. Anything smaller than
/// 320×240 counts as invalid and yields `None` (same floor as the C++ version).
pub fn parse_window_size(text: &str) -> Option<(i32, i32)> {
    let (width, height) = text.trim().split_once('x')?;
    let width = width.trim().parse::<i32>().ok()?;
    let height = height.trim().parse::<i32>().ok()?;
    (width >= 320 && height >= 240).then_some((width, height))
}

/// 默认窗口尺寸：设置里的值有效就用它，否则 [`DEFAULT_WINDOW_SIZE`]。
/// The default window size: the configured value when valid, otherwise
/// [`DEFAULT_WINDOW_SIZE`].
pub fn default_window_size(db: &Database) -> (i32, i32) {
    let stored = get(db, keys::DEFAULT_SIZE, "");
    parse_window_size(&stored).unwrap_or(DEFAULT_WINDOW_SIZE)
}

/// 按 [`keys::THEME`] 的取值设置 libadwaita 的配色：浅色、深色或跟随系统。
/// Applies [`keys::THEME`] to the libadwaita color scheme: light, dark, or
/// whatever the system uses.
pub fn apply_theme(db: &Database) {
    let scheme = match get(db, keys::THEME, "system").as_str() {
        "light" => adw::ColorScheme::ForceLight,
        "dark" => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::Default,
    };
    adw::StyleManager::default().set_color_scheme(scheme);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_and_bool_round_trip() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(get(&db, keys::THEME, "system"), "system");
        set(&db, keys::THEME, "dark").unwrap();
        assert_eq!(get(&db, keys::THEME, "system"), "dark");

        assert!(!get_bool(&db, keys::AUTO_UPLOAD_ON_EXIT, false));
        set_bool(&db, keys::AUTO_UPLOAD_ON_EXIT, true).unwrap();
        assert!(get_bool(&db, keys::AUTO_UPLOAD_ON_EXIT, false));
        set_bool(&db, keys::AUTO_UPLOAD_ON_EXIT, false).unwrap();
        assert!(!get_bool(&db, keys::AUTO_UPLOAD_ON_EXIT, true));
    }

    #[test]
    fn webdav_base_is_trimmed_and_never_empty() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(webdav_base(&db), DEFAULT_WEBDAV_BASE);
        for (stored, expected) in [
            (" /dav/saves/ ", "dav/saves"),
            ("///", DEFAULT_WEBDAV_BASE),
            ("   ", DEFAULT_WEBDAV_BASE),
            ("kirisame-saves", "kirisame-saves"),
        ] {
            set(&db, keys::WEBDAV_BASE, stored).unwrap();
            assert_eq!(webdav_base(&db), expected, "stored: {stored:?}");
        }
    }

    #[test]
    fn window_size_parsing() {
        assert_eq!(parse_window_size("1280x720"), Some((1280, 720)));
        assert_eq!(parse_window_size(" 1920 x 1080 "), Some((1920, 1080)));
        // 下限与 C++ 版一致。Same floor as the C++ version.
        assert_eq!(parse_window_size("320x240"), Some((320, 240)));
        assert_eq!(parse_window_size("319x240"), None);
        assert_eq!(parse_window_size("1280x200"), None);
        assert_eq!(parse_window_size("1280"), None);
        assert_eq!(parse_window_size("widexhigh"), None);
        assert_eq!(parse_window_size(""), None);
        assert_eq!(parse_window_size("0x0"), None);

        let db = Database::open_in_memory().unwrap();
        assert_eq!(default_window_size(&db), DEFAULT_WINDOW_SIZE);
        set(&db, keys::DEFAULT_SIZE, "1024x768").unwrap();
        assert_eq!(default_window_size(&db), (1024, 768));
        set(&db, keys::DEFAULT_SIZE, "garbage").unwrap();
        assert_eq!(default_window_size(&db), DEFAULT_WINDOW_SIZE);
    }

    #[test]
    fn settings_survive_reopening() {
        // 设置存在数据库文件里，重开之后必须还在。
        // Settings live in the database file and must survive reopening it.
        let dir =
            std::env::temp_dir().join(format!("kirisame-settings-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = crate::paths::prepare_data_dir_in(&dir)
            .unwrap()
            .join("library.db");
        {
            let db = Database::open(&path).unwrap();
            set(&db, keys::WEBDAV_URL, "https://dav.example.invalid/").unwrap();
            set(&db, keys::DEFAULT_SIZE, "1600x900").unwrap();
        }
        let db = Database::open(&path).unwrap();
        assert_eq!(
            get(&db, keys::WEBDAV_URL, ""),
            "https://dav.example.invalid/"
        );
        assert_eq!(default_window_size(&db), (1600, 900));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
