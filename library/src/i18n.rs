// SPDX-License-Identifier: AGPL-3.0-only
//! 界面文字的中英文对照表。
//!
//! 这里没有使用 gettext：译文直接写在 `lookup` 的 `match` 里，键名与 C++ 版
//! `I18n.cpp` 相同。用中文还是英文由 [`set_language`] 决定，启动时按
//! `LC_ALL` → `LC_MESSAGES` → `LANG` 的顺序取系统语言，以 `zh` 开头就用中文。
//!
//! 译文沿用 C++ 版的 printf 风格占位符（`%s`、`%d`、`%g`），用 [`trf`] 填值。
//! `.ui` 模板里的固定文字由代码在控件构造完成后用 [`tr`] 设置，所以模板文件里
//! 看不到需要翻译的字符串。
//!
//! English and Chinese UI strings.
//!
//! gettext is not used: the translations live in the `match` of `lookup`,
//! with the same keys as `I18n.cpp` in the C++ version. [`set_language`] picks
//! the language; at startup the system language is taken from `LC_ALL`, then
//! `LC_MESSAGES`, then `LANG`, and anything starting with `zh` selects Chinese.
//!
//! Translations keep the printf-style placeholders of the C++ version (`%s`,
//! `%d`, `%g`); fill them with [`trf`]. Static text of `.ui` templates is set
//! from code with [`tr`] once the widget is constructed, so the template files
//! contain no strings that would need translating.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

/// 当前是否使用中文。默认值在第一次读取时按系统语言确定。
/// Whether Chinese is currently in use. The default is derived from the
/// system language the first time it is read.
static CHINESE: AtomicBool = AtomicBool::new(false);

/// 记录 [`CHINESE`] 是否已经被初始化。
/// Remembers whether [`CHINESE`] has been initialized.
static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// 依次读取 `LC_ALL`、`LC_MESSAGES`、`LANG`，空串按未设置处理。
/// Reads `LC_ALL`, `LC_MESSAGES` and `LANG`, treating empty values as unset.
fn locale_variables() -> (Option<String>, Option<String>, Option<String>) {
    let read = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    (read("LC_ALL"), read("LC_MESSAGES"), read("LANG"))
}

/// 三个语言变量里第一个有值的那个。
/// The first of the three locale variables that has a value.
fn first_locale<'a>(
    lc_all: Option<&'a str>,
    lc_messages: Option<&'a str>,
    lang: Option<&'a str>,
) -> &'a str {
    lc_all.or(lc_messages).or(lang).unwrap_or_default()
}

/// 按系统语言判断是否用中文：以 `zh` 开头就是。
/// Decides from the system language whether Chinese is used: yes when it
/// starts with `zh`.
fn chinese_for(lc_all: Option<&str>, lc_messages: Option<&str>, lang: Option<&str>) -> bool {
    first_locale(lc_all, lc_messages, lang).starts_with("zh")
}

/// 是否使用中文。Is Chinese in use?
pub fn is_chinese() -> bool {
    // 惰性初始化：进程启动时不一定有人调用 set_language。
    // Lazy initialization: set_language is not necessarily called at startup.
    if !INITIALIZED.load(Ordering::Relaxed) {
        CHINESE.store(detect_chinese(), Ordering::Relaxed);
        INITIALIZED.store(true, Ordering::Relaxed);
    }
    CHINESE.load(Ordering::Relaxed)
}

/// 切换界面语言。`lang` 为 `None` 时回到按系统语言判断。
///
/// Switches the UI language. `lang = None` returns to the system language.
pub fn set_language(lang: Option<&str>) {
    let chinese = match lang {
        // 传了语言就只看它是否以 zh 开头。
        // With a language given, only its zh prefix matters.
        Some(lang) => lang.starts_with("zh"),
        None => detect_chinese(),
    };
    CHINESE.store(chinese, Ordering::Relaxed);
    INITIALIZED.store(true, Ordering::Relaxed);
}

/// 按环境变量判断是否用中文。
/// Decides from the environment variables whether Chinese is used.
fn detect_chinese() -> bool {
    let (lc_all, lc_messages, lang) = locale_variables();
    chinese_for(lc_all.as_deref(), lc_messages.as_deref(), lang.as_deref())
}

/// 取一条译文的原文和当前语言的译文，找不到时原样返回键名。
/// Returns the translation for the current language, or the key itself when
/// there is none.
pub fn tr(key: &str) -> String {
    match lookup(key) {
        Some((zh, en)) => String::from(if is_chinese() { zh } else { en }),
        // 不认识的键原样返回：界面上出现键名就说明有一条译文漏了。
        // Unknown keys come back unchanged: a key showing up in the UI means a
        // translation is missing.
        None => key.to_owned(),
    }
}

/// 取一条译文并按出现顺序把 `%s`、`%d`、`%g` 换成 `args`。
/// 参数多于占位符时多出的部分被忽略；占位符多于参数时剩下的原样保留。
///
/// Takes a translation and substitutes `%s`, `%d` and `%g` with `args` in the
/// order they appear. Extra arguments are ignored; placeholders without an
/// argument are left as they are.
pub fn trf(key: &str, args: &[&dyn fmt::Display]) -> String {
    let mut text = tr(key);
    for arg in args {
        let next = ["%s", "%d", "%g"]
            .iter()
            .filter_map(|marker| text.find(marker))
            .min();
        match next {
            Some(at) => text.replace_range(at..at + 2, &arg.to_string()),
            None => break,
        }
    }
    text
}

/// 系统语言，用于挑选 VNDB 标题：`zh-Hans`、`zh-Hant`、`ja`、`en`，无法判断时为空串。
///
/// Returns the system language used to pick VNDB titles: `zh-Hans`, `zh-Hant`,
/// `ja` or `en`; an empty string when it cannot be told.
pub fn system_language() -> String {
    let (lc_all, lc_messages, lang) = locale_variables();
    language_for(lc_all.as_deref(), lc_messages.as_deref(), lang.as_deref())
}

/// [`system_language`] 的纯函数形式，参数是三个语言变量的取值。
/// Pure form of [`system_language`], taking the three locale variables.
fn language_for(lc_all: Option<&str>, lc_messages: Option<&str>, lang: Option<&str>) -> String {
    let raw = first_locale(lc_all, lc_messages, lang);
    // "zh_CN.UTF-8" → "zh_CN" → "zh"：先去掉编码和修饰，地区决定简体还是繁体。
    // "zh_CN.UTF-8" → "zh_CN" → "zh": drop the codeset and the modifier
    // first; the region then decides simplified versus traditional.
    let tag = raw
        .split('.')
        .next()
        .unwrap_or_default()
        .split('@')
        .next()
        .unwrap_or_default();
    if tag.starts_with("zh") {
        let traditional = ["TW", "HK", "MO", "Hant"]
            .iter()
            .any(|region| tag.contains(region));
        return if traditional { "zh-Hant" } else { "zh-Hans" }.to_owned();
    }
    for (prefix, language) in [("ja", "ja"), ("en", "en")] {
        if tag.starts_with(prefix) {
            return language.to_owned();
        }
    }
    String::new()
}

/// 全部译文：键 →（中文，英文）。到 `error` 为止，键名、文字和顺序都与 C++ 版
/// `I18n.cpp` 相同，方便两边对照；其间只有 `batch_none_found` 是新增的，见该处的注释。
/// 文件末尾另有一组只属于 Rust 版界面的键（从 `lt_minute` 开始），放在最后是为了不
/// 打乱前面的对照。
///
/// Every translation: key → (Chinese, English). Up to `error`, keys, strings
/// and order match `I18n.cpp` of the C++ version so the two can be compared
/// side by side; the only addition in between is `batch_none_found`, see the
/// comment there. At the end follows a group of keys that only the Rust UI
/// uses (starting with `lt_minute`), kept last so as not to disturb the
/// comparison above.
fn lookup(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "app_title" => ("Kirisame 游戏库", "Kirisame Library"),
        "nav_library" => ("游戏库", "Library"),
        "nav_stats" => ("统计", "Stats"),
        "nav_settings" => ("设置", "Settings"),
        "add_game" => ("添加游戏", "Add Game"),
        "search_placeholder" => ("搜索游戏…", "Search games…"),
        "empty_title" => ("还没有游戏", "No games yet"),
        "empty_body" => (
            "点击右上角“添加游戏”导入游戏目录或 XP3 包",
            "Click “Add Game” to import a game folder or an XP3 archive",
        ),
        "sort_recent" => ("最近游玩", "Recently played"),
        "sort_added" => ("添加时间", "Date added"),
        "sort_name" => ("名称", "Name"),
        "sort_rating" => ("评分", "Rating"),
        "sort_time" => ("游玩时长", "Playtime"),
        "filter_all" => ("全部", "All"),
        "status_0" => ("未开始", "Not started"),
        "status_1" => ("在玩", "Playing"),
        "status_2" => ("通关", "Finished"),
        "status_3" => ("搁置", "On hold"),
        "play" => ("开始游戏", "Play"),
        "playing" => ("游戏中…", "Running…"),
        "upload_saves" => ("上传存档", "Upload saves"),
        "download_saves" => ("下载存档", "Download saves"),
        "sync_saves" => ("同步存档", "Sync saves"),
        "save_patterns" => ("存档范围", "Save scope"),
        "window_options" => ("窗口", "Window"),
        "fullscreen" => ("全屏启动", "Fullscreen"),
        "window_size" => ("窗口尺寸", "Window size"),
        "match_vndb" => ("匹配 VNDB", "Match VNDB"),
        "open_vndb" => ("在 VNDB 打开", "Open in VNDB"),
        "remove_game" => ("移除游戏", "Remove game"),
        "confirm_remove" => (
            "从库中移除“%s”?游戏文件不会被删除。",
            "Remove “%s” from the library? Game files are kept.",
        ),
        "remove" => ("移除", "Remove"),
        "cancel" => ("取消", "Cancel"),
        "confirm" => ("确认删除", "Confirm"),
        "batch_select" => ("批量选择", "Select games"),
        "batch_selected" => ("已选 %d 个", "%d selected"),
        "batch_select_all" => ("全选", "Select all"),
        "batch_exit" => ("完成", "Done"),
        "batch_upload" => ("上传存档", "Upload saves"),
        "batch_download" => ("下载存档", "Download saves"),
        "batch_del_cloud" => ("删除云端存档", "Delete cloud saves"),
        "batch_del_local" => ("删除本地存档", "Delete local saves"),
        "batch_remove" => ("移出游戏库", "Remove from library"),
        // C++ 版里 batch_none 定义了两次（另一次是下面 batch_none_found 的文字），
        // 而它的 unordered_map 保留先出现的那个，所以 batch_none 一直是"请先选择游戏"。
        // 批量导入对话框却拿它当"没有发现新游戏"用，于是显示出错误的提示。这里拆成
        // 两个键，各用各的。
        //
        // The C++ version defines batch_none twice (the second one being the
        // text of batch_none_found below) and its unordered_map keeps the
        // first definition, so batch_none always meant "Select games first".
        // The batch import dialog used it as "No new games found" and showed
        // the wrong message. They are two separate keys here, each used where
        // it belongs.
        "batch_none" => ("请先选择游戏", "Select games first"),
        "batch_none_found" => ("没有发现新游戏", "No new games found"),
        "batch_confirm_title" => ("批量操作确认", "Confirm batch operation"),
        "batch_del_cloud_body" => (
            "将永久删除 %d 个游戏的云端存档(saves.tar),此操作无法恢复。",
            "Permanently delete the cloud saves archive of %d game(s)? This cannot be undone.",
        ),
        "batch_del_local_body" => (
            "将永久删除 %d 个游戏本地匹配范围的存档文件,此操作无法恢复。",
            "Permanently delete the local save files of %d game(s)? This cannot be undone.",
        ),
        "batch_remove_body" => (
            "将 %d 个游戏移出游戏库(游戏文件与存档不会被删除)。",
            "Remove %d game(s) from the library? Game files and saves are kept.",
        ),
        "batch_done_fmt" => (
            "批量操作完成:成功 %d,失败 %d",
            "Batch done: %d ok, %d failed",
        ),
        "apply" => ("应用", "Apply"),
        "ok" => ("确定", "OK"),
        "close" => ("关闭", "Close"),
        "developer" => ("开发商", "Developer"),
        "released" => ("发售日期", "Released"),
        "rating" => ("评分", "Rating"),
        "length" => ("推定时长", "Length"),
        "playtime" => ("游玩时长", "Playtime"),
        "total_playtime" => ("累计时长", "Total time"),
        "last_played" => ("上次游玩", "Last played"),
        "sessions" => ("游玩记录", "Sessions"),
        "tags" => ("标签", "Tags"),
        "description_none" => (
            "暂无介绍。可在“匹配 VNDB”后自动获取。",
            "No description yet. Fetch it via “Match VNDB”.",
        ),
        "never" => ("从未游玩", "Never played"),
        "stats_total" => ("总时长", "Total"),
        "stats_week" => ("本周", "This week"),
        "stats_month" => ("本月", "This month"),
        "stats_per_game" => ("每游戏时长", "Time per game"),
        "stats_recent_sessions" => ("最近游玩记录", "Recent sessions"),
        "settings_appearance" => ("外观", "Appearance"),
        "theme" => ("主题", "Theme"),
        "theme_system" => ("跟随系统", "Follow system"),
        "theme_light" => ("浅色", "Light"),
        "theme_dark" => ("深色", "Dark"),
        "settings_vndb" => ("VNDB", "VNDB"),
        "vndb_token" => (
            "API Token(可选,用于查询限制更宽松)",
            "API token (optional, relaxes rate limits)",
        ),
        "vndb_lang" => ("标题语言", "Title language"),
        "vndb_lang_auto" => ("跟随系统", "Follow system"),
        "vndb_lang_orig" => ("原文标题", "Original"),
        "vndb_nsfw" => ("隐藏敏感封面", "Hide sensitive covers"),
        "settings_webdav" => ("WebDAV 云存档", "WebDAV cloud saves"),
        "webdav_url" => ("服务器地址", "Server URL"),
        "webdav_url_tip" => (
            "需带协议头(如 https://dav.jianguoyun.com/dav/);不带协议头时按 https:// 处理",
            "Include the scheme (e.g. https://dav.jianguoyun.com/dav/); https:// is assumed when missing",
        ),
        "webdav_url_hint" => (
            "如 https://dav.jianguoyun.com/dav/",
            "e.g. https://dav.jianguoyun.com/dav/",
        ),
        "webdav_user" => ("用户名", "Username"),
        "webdav_pass" => ("密码 / 应用密码", "Password / app password"),
        "webdav_base" => ("远端目录", "Remote folder"),
        "webdav_test" => ("测试连接", "Test connection"),
        "webdav_ok" => ("WebDAV 连接成功", "WebDAV connection OK"),
        "settings_game" => ("游戏", "Games"),
        "default_size" => ("默认窗口尺寸", "Default window size"),
        "auto_upload_exit" => ("游戏退出后自动上传存档", "Upload saves after a game exits"),
        "player_missing" => (
            "未找到 kirisame 播放器,请先构建引擎或设置 KIRISAME_PLAYER 环境变量。",
            "Could not find the kirisame player. Build the engine or set KIRISAME_PLAYER.",
        ),
        "launch_failed" => ("启动游戏失败:%s", "Failed to launch game: %s"),
        "ons_missing" => (
            "未找到 onsyuri(ONS 引擎),请先构建 onsyuri 或设置 KIRISAME_ONSYURI 环境变量。",
            "Could not find onsyuri (ONS engine). Build onsyuri or set KIRISAME_ONSYURI.",
        ),
        "engine_label" => ("引擎", "Engine"),
        "engine_kiri" => ("KiriKiri(krkr2)", "KiriKiri (krkr2)"),
        "engine_ons" => ("ONS(ONScripter-yuri)", "ONS (ONScripter-yuri)"),
        "add_game_title" => ("添加游戏", "Add Game"),
        "add_pick_folder" => ("选择游戏目录…", "Choose game folder…"),
        "add_pick_xp3" => ("选择 XP3 文件…", "Choose XP3 file…"),
        "add_none_selected" => (
            "尚未选择游戏目录或 XP3 文件",
            "No game folder or XP3 file selected",
        ),
        "add_search_label" => ("VNDB 搜索", "VNDB search"),
        "add_search_hint" => (
            "输入名称搜索,选定后自动补全封面与介绍",
            "Search by name; picking a result fills cover and description",
        ),
        "add_search" => ("搜索", "Search"),
        "add_skip" => ("暂不匹配,直接添加", "Add without metadata"),
        "add_done" => ("已添加到游戏库", "Added to the library"),
        "add_exists" => ("该游戏已在库中", "This game is already in the library"),
        "searching" => ("搜索中…", "Searching…"),
        "no_results" => ("没有匹配结果", "No results"),
        "select_result" => ("选定", "Select"),
        "cover_failed" => ("封面下载失败", "Cover download failed"),
        "sync_none" => ("没有发现需要同步的存档", "No save files to sync"),
        "sync_uploaded" => ("已上传 %d 个文件", "Uploaded %d file(s)"),
        "sync_downloaded" => ("已下载 %d 个文件", "Downloaded %d file(s)"),
        "sync_conflict" => ("冲突:%s(%s)", "Conflict: %s (%s)"),
        "sync_failed" => ("同步失败:%s", "Sync failed: %s"),
        "sync_running" => ("正在同步…", "Syncing…"),
        "hours_short" => ("%g 小时", "%g h"),
        "minutes_short" => ("%d 分钟", "%d min"),
        "game_running" => ("游戏正在运行", "A game is running"),
        "game_details" => ("详细信息", "Details"),
        "batch_import" => ("批量导入", "Batch import"),
        "batch_pick_folder" => ("选择扫描目录…", "Choose folder to scan…"),
        "batch_found" => ("找到 %d 个新游戏", "Found %d new game(s)"),
        "import_selected" => ("导入所选", "Import selected"),
        "batch_imported" => (
            "已导入 %d 个游戏,正在自动匹配 VNDB…",
            "Imported %d game(s); auto-matching VNDB…",
        ),
        "batch_match_done" => ("VNDB 自动匹配完成", "VNDB auto-match finished"),
        "vndb_refresh_title" => ("刷新 VNDB 数据?", "Refresh VNDB data?"),
        "vndb_refresh_body" => (
            "标题语言已更改。是否重新获取所有已匹配游戏的 VNDB 数据以更新标题?",
            "Title language changed. Re-fetch VNDB data for all matched games to update titles?",
        ),
        "refresh" => ("刷新", "Refresh"),
        "vndb_refresh_done" => ("VNDB 数据刷新完成", "VNDB data refresh finished"),
        "storage" => ("存储", "Storage"),
        "cover_cache" => ("封面缓存", "Cover cache"),
        "clear_cover_cache" => ("清除", "Clear"),
        "cache_cleared" => (
            "封面缓存已清除，VNDB 封面将按需重新下载",
            "Cover cache cleared; VNDB covers re-download on demand",
        ),
        "open_log" => ("查看日志", "View log"),
        "error" => ("错误", "Error"),
        // ---- 以下只属于 Rust 版界面，C++ 版的 I18n.cpp 里没有对应的键。
        // Everything below belongs to the Rust UI only; I18n.cpp of the C++
        // version has no counterpart for these keys.
        // 一次游玩记录不足一分钟时的时长。Length of a session under a minute.
        "lt_minute" => ("不足 1 分钟", "under 1 min"),
        // 详情页上游玩状态下拉框旁边的说明。Label beside the status drop-down
        // on the detail page.
        "status_label" => ("状态", "Status"),
        // 详情页"窗口"弹出框里两个数值按钮的提示。Tooltips of the two spin
        // buttons in the "Window" popover of the detail page.
        "window_width" => ("宽度", "Width"),
        "window_height" => ("高度", "Height"),
        // 详情页还没有游玩记录时的一行说明。Shown on the detail page while
        // the game has no sessions.
        "no_sessions" => ("还没有游玩记录", "No sessions yet"),
        // 侧栏标题栏"关于"按钮的提示，也是对话框的名字。Tooltip of the About
        // button in the sidebar's header bar, and the dialog's name.
        "about" => ("关于", "About"),
        // "关于"对话框里致谢分组的名字。Names of the credit sections in the
        // About dialog.
        "about_credits_engine" => ("引擎", "Engines"),
        "about_credits_ui" => ("界面与库", "Interface and libraries"),
        // 详情页"存档范围"按钮的提示。Tooltip of the "Save scope" button on
        // the detail page.
        "save_patterns_hint" => (
            "每行一个通配符，匹配游戏目录的顶层条目，不看大小写",
            "One glob per line, matched against the top-level entries of the game folder, case-insensitively",
        ),
        // 同上，ONS 游戏：脚本用 savedir 指定的存档目录要自己加进来。The same
        // for an ONS game: the save folder named by the script's savedir has
        // to be added by hand.
        "save_patterns_ons_hint" => (
            "每行一个通配符，匹配游戏目录的顶层条目，不看大小写；脚本用 savedir 指定的存档目录要自己加进来",
            "One glob per line, matched against the top-level entries of the game folder, case-insensitively; add the save folder named by the script's savedir yourself",
        ),
        // 启动时发现有游戏的路径不存在：一个列出全部的模态对话框。
        // Shown at start-up when the path of a game is gone: one modal dialog
        // listing all of them.
        "missing_games_title" => ("找不到 %d 个游戏", "%d game(s) not found"),
        "missing_games_body" => (
            "这些游戏的位置已经不存在（所在的磁盘或网络盘可能没有挂载）：\n\n%s\n\n要把它们继续留在游戏库里吗？",
            "The location of these games no longer exists (the disk or network drive may not be mounted):\n\n%s\n\nKeep them in the library?",
        ),
        "missing_games_more" => ("……还有 %d 个", "… and %d more"),
        "missing_games_keep" => ("保留", "Keep"),
        "missing_games_remove" => ("从游戏库移除", "Remove from library"),
        // 没填服务器地址就点了"测试连接"。Shown when "Test connection" is
        // clicked without a server address.
        "webdav_not_configured" => (
            "请先填写 WebDAV 服务器地址",
            "Enter the WebDAV server address first",
        ),
        // 添加游戏、批量导入和多选模式（第四个里程碑）用到的文字。
        // Strings of adding games, importing in bulk and selection mode
        // (milestone 4).
        // 搜索框是空的就点了搜索。Search was pressed with an empty entry.
        "search_empty" => ("请输入要搜索的名称", "Enter a name to search for"),
        // 批量导入时正在扫描目录。Shown while a folder is being scanned.
        "scanning" => ("正在扫描…", "Scanning…"),
        // 详情页上重新匹配元数据的按钮，也是那个对话框的标题。The button that
        // matches metadata again on the detail page, and the title of its
        // dialog.
        "match_meta" => ("匹配元数据", "Match metadata"),
        // 选定的元数据写回了游戏。The picked metadata was written to the game.
        "meta_applied" => ("已更新元数据", "Metadata updated"),
        // 写数据库没成。Writing the database failed.
        "add_failed" => ("添加失败：%s", "Could not add the game: %s"),
        // 确认批量操作的对话框里，说明有几个正在运行的游戏不参与。
        // In the confirmation of a batch: how many running games take no
        // part.
        "batch_skipped_running" => (
            "有 %d 个正在运行的游戏不会被改动。",
            "%d running game(s) are left alone.",
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一组语言变量的取值：(LC_ALL, LC_MESSAGES, LANG)。
    /// A set of locale variable values: (LC_ALL, LC_MESSAGES, LANG).
    type Locales<'a> = (Option<&'a str>, Option<&'a str>, Option<&'a str>);

    /// 当前语言是全局状态，而测试默认并行运行：所有改语言的测试必须先拿到这把锁，
    /// 否则会互相覆盖，测试时过时不过。
    ///
    /// The current language is global state and tests run in parallel by
    /// default: every test that changes it must take this lock first, or they
    /// overwrite each other and pass or fail at random.
    static LANGUAGE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 取上述锁，直到返回值离开作用域。Take the lock above until the returned
    /// guard goes out of scope.
    fn lock_language() -> std::sync::MutexGuard<'static, ()> {
        std::sync::Mutex::lock(&LANGUAGE_LOCK).unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 固定住语言再测试，免得受运行测试的机器的语言影响；离开作用域时恢复成
    /// 按系统语言判断。
    ///
    /// Pins the language for a test so that the machine running the tests
    /// does not matter; restores the system language when it goes out of scope.
    struct PinLanguage;

    impl Drop for PinLanguage {
        fn drop(&mut self) {
            set_language(None);
        }
    }

    #[test]
    fn translates_in_both_languages() {
        let _lock = lock_language();
        let _pin = PinLanguage;
        set_language(Some("zh_CN"));
        assert!(is_chinese());
        assert_eq!(tr("nav_library"), "游戏库");
        set_language(Some("en_US"));
        assert!(!is_chinese());
        assert_eq!(tr("nav_library"), "Library");
    }

    #[test]
    fn unknown_keys_are_returned_unchanged() {
        let _lock = lock_language();
        let _pin = PinLanguage;
        set_language(Some("en_US"));
        assert_eq!(tr("no-such-key"), "no-such-key");
    }

    #[test]
    fn fills_placeholders_in_order() {
        let _lock = lock_language();
        let _pin = PinLanguage;
        set_language(Some("en_US"));
        assert_eq!(
            trf("confirm_remove", &[&"Saya no Uta"]),
            "Remove “Saya no Uta” from the library? Game files are kept."
        );
        assert_eq!(
            trf("batch_done_fmt", &[&3, &1]),
            "Batch done: 3 ok, 1 failed"
        );
        set_language(Some("zh_CN"));
        assert_eq!(trf("batch_selected", &[&12]), "已选 12 个");
        // 参数不足时剩下的占位符保留。Placeholders without an argument stay.
        assert_eq!(trf("batch_done_fmt", &[&3]), "批量操作完成:成功 3,失败 %d");
    }

    #[test]
    fn the_duplicated_cpp_key_is_split_in_two() {
        // C++ 版这两个提示共用一个键；这里各有各的键，文字都还在。
        // The C++ version shares one key between both messages; here each has
        // its own, and both texts are kept.
        let _lock = lock_language();
        let _pin = PinLanguage;
        set_language(Some("en_US"));
        assert_eq!(tr("batch_none"), "Select games first");
        assert_eq!(tr("batch_none_found"), "No new games found");
    }

    #[test]
    fn system_language_tagging() {
        // 用纯函数测试，不改进程的环境变量（并行运行的其它测试会读到）。
        // The pure function is tested so that the process environment is left
        // alone; other tests running in parallel would read the changes.
        let cases: &[(Locales<'_>, &str, bool)] = &[
            ((None, None, None), "", false),
            ((None, None, Some("zh_CN.UTF-8")), "zh-Hans", true),
            ((None, None, Some("zh_TW")), "zh-Hant", true),
            ((None, None, Some("zh-HK.UTF-8")), "zh-Hant", true),
            ((None, None, Some("zh-Hant")), "zh-Hant", true),
            ((None, None, Some("zh_SG")), "zh-Hans", true),
            ((None, None, Some("zh")), "zh-Hans", true),
            ((None, None, Some("ja_JP.UTF-8")), "ja", false),
            ((None, None, Some("en_GB")), "en", false),
            ((None, None, Some("fr_FR")), "", false),
            // LC_MESSAGES 优先于 LANG。LC_MESSAGES wins over LANG.
            ((None, Some("ja_JP"), Some("en_US")), "ja", false),
            // LC_ALL 优先于其它两项。LC_ALL wins over both.
            ((Some("zh_CN"), Some("ja_JP"), None), "zh-Hans", true),
        ];
        for ((lc_all, lc_messages, lang), language, chinese) in cases {
            assert_eq!(language_for(*lc_all, *lc_messages, *lang), *language);
            assert_eq!(chinese_for(*lc_all, *lc_messages, *lang), *chinese);
        }
        // 空串由 locale_variables 过滤掉，这里相当于"未设置"。
        // Empty strings are filtered out by locale_variables, so passing None
        // here is the same as an unset variable.
        assert_eq!(language_for(None, Some("ja_JP"), Some("en_US")), "ja");
    }
}
