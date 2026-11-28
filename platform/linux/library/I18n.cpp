// SPDX-License-Identifier: AGPL-3.0-only
#include "I18n.hpp"

#include <cstdlib>
#include <unordered_map>

namespace kr2lib {

namespace {

struct Entry {
  const char *zh;
  const char *en;
};

// clang-format off
const std::unordered_map<std::string, Entry> &table() {
  static const std::unordered_map<std::string, Entry> kTable = {
      {"app_title", {"Kirisame 游戏库", "Kirisame Library"}},
      {"nav_library", {"游戏库", "Library"}},
      {"nav_stats", {"统计", "Stats"}},
      {"nav_settings", {"设置", "Settings"}},
      {"add_game", {"添加游戏", "Add Game"}},
      {"search_placeholder", {"搜索游戏…", "Search games…"}},
      {"empty_title", {"还没有游戏", "No games yet"}},
      {"empty_body", {"点击右上角“添加游戏”导入游戏目录或 XP3 包",
                      "Click “Add Game” to import a game folder or an XP3 archive"}},
      {"sort_recent", {"最近游玩", "Recently played"}},
      {"sort_added", {"添加时间", "Date added"}},
      {"sort_name", {"名称", "Name"}},
      {"sort_rating", {"评分", "Rating"}},
      {"sort_time", {"游玩时长", "Playtime"}},
      {"filter_all", {"全部", "All"}},
      {"status_0", {"未开始", "Not started"}},
      {"status_1", {"在玩", "Playing"}},
      {"status_2", {"通关", "Finished"}},
      {"status_3", {"搁置", "On hold"}},
      {"play", {"开始游戏", "Play"}},
      {"playing", {"游戏中…", "Running…"}},
      {"upload_saves", {"上传存档", "Upload saves"}},
      {"download_saves", {"下载存档", "Download saves"}},
      {"sync_saves", {"同步存档", "Sync saves"}},
      {"save_patterns", {"存档范围", "Save scope"}},
      {"window_options", {"窗口", "Window"}},
      {"fullscreen", {"全屏启动", "Fullscreen"}},
      {"window_size", {"窗口尺寸", "Window size"}},
      {"match_vndb", {"匹配 VNDB", "Match VNDB"}},
      {"open_vndb", {"在 VNDB 打开", "Open in VNDB"}},
      {"remove_game", {"移除游戏", "Remove game"}},
      {"confirm_remove", {"从库中移除“%s”?游戏文件不会被删除。", "Remove “%s” from the library? Game files are kept."}},
      {"remove", {"移除", "Remove"}},
      {"cancel", {"取消", "Cancel"}},
      {"confirm", {"确认删除", "Confirm"}},
      {"batch_select", {"批量选择", "Select games"}},
      {"batch_selected", {"已选 %d 个", "%d selected"}},
      {"batch_select_all", {"全选", "Select all"}},
      {"batch_exit", {"完成", "Done"}},
      {"batch_upload", {"上传存档", "Upload saves"}},
      {"batch_download", {"下载存档", "Download saves"}},
      {"batch_del_cloud", {"删除云端存档", "Delete cloud saves"}},
      {"batch_del_local", {"删除本地存档", "Delete local saves"}},
      {"batch_remove", {"移出游戏库", "Remove from library"}},
      {"batch_none", {"请先选择游戏", "Select games first"}},
      {"batch_confirm_title", {"批量操作确认", "Confirm batch operation"}},
      {"batch_del_cloud_body", {"将永久删除 %d 个游戏的云端存档(saves.tar),此操作无法恢复。",
                                "Permanently delete the cloud saves archive of %d game(s)? This cannot be undone."}},
      {"batch_del_local_body", {"将永久删除 %d 个游戏本地匹配范围的存档文件,此操作无法恢复。",
                                "Permanently delete the local save files of %d game(s)? This cannot be undone."}},
      {"batch_remove_body", {"将 %d 个游戏移出游戏库(游戏文件与存档不会被删除)。",
                             "Remove %d game(s) from the library? Game files and saves are kept."}},
      {"batch_done_fmt", {"批量操作完成:成功 %d,失败 %d", "Batch done: %d ok, %d failed"}},
      {"apply", {"应用", "Apply"}},
      {"ok", {"确定", "OK"}},
      {"close", {"关闭", "Close"}},
      {"developer", {"开发商", "Developer"}},
      {"released", {"发售日期", "Released"}},
      {"rating", {"评分", "Rating"}},
      {"length", {"推定时长", "Length"}},
      {"playtime", {"游玩时长", "Playtime"}},
      {"total_playtime", {"累计时长", "Total time"}},
      {"last_played", {"上次游玩", "Last played"}},
      {"sessions", {"游玩记录", "Sessions"}},
      {"tags", {"标签", "Tags"}},
      {"description_none", {"暂无介绍。可在“匹配 VNDB”后自动获取。", "No description yet. Fetch it via “Match VNDB”."}},
      {"never", {"从未游玩", "Never played"}},
      {"stats_total", {"总时长", "Total"}},
      {"stats_week", {"本周", "This week"}},
      {"stats_month", {"本月", "This month"}},
      {"stats_per_game", {"每游戏时长", "Time per game"}},
      {"stats_recent_sessions", {"最近游玩记录", "Recent sessions"}},
      {"settings_appearance", {"外观", "Appearance"}},
      {"theme", {"主题", "Theme"}},
      {"theme_system", {"跟随系统", "Follow system"}},
      {"theme_light", {"浅色", "Light"}},
      {"theme_dark", {"深色", "Dark"}},
      {"settings_vndb", {"VNDB", "VNDB"}},
      {"vndb_token", {"API Token(可选,用于查询限制更宽松)", "API token (optional, relaxes rate limits)"}},
      {"vndb_lang", {"标题语言", "Title language"}},
      {"vndb_lang_auto", {"跟随系统", "Follow system"}},
      {"vndb_lang_orig", {"原文标题", "Original"}},
      {"vndb_nsfw", {"隐藏敏感封面", "Hide sensitive covers"}},
      {"settings_webdav", {"WebDAV 云存档", "WebDAV cloud saves"}},
      {"webdav_url", {"服务器地址", "Server URL"}},
      {"webdav_url_tip", {"需带协议头(如 https://dav.jianguoyun.com/dav/);不带协议头时按 https:// 处理",
                          "Include the scheme (e.g. https://dav.jianguoyun.com/dav/); https:// is assumed when missing"}},
      {"webdav_url_hint", {"如 https://dav.jianguoyun.com/dav/", "e.g. https://dav.jianguoyun.com/dav/"}},
      {"webdav_user", {"用户名", "Username"}},
      {"webdav_pass", {"密码 / 应用密码", "Password / app password"}},
      {"webdav_base", {"远端目录", "Remote folder"}},
      {"webdav_test", {"测试连接", "Test connection"}},
      {"webdav_ok", {"WebDAV 连接成功", "WebDAV connection OK"}},
      {"settings_game", {"游戏", "Games"}},
      {"default_size", {"默认窗口尺寸", "Default window size"}},
      {"auto_upload_exit", {"游戏退出后自动上传存档", "Upload saves after a game exits"}},
      {"player_missing", {"未找到 kirisame 播放器,请先构建引擎或设置 KIRISAME_PLAYER 环境变量。",
                          "Could not find the kirisame player. Build the engine or set KIRISAME_PLAYER."}},
      {"launch_failed", {"启动游戏失败:%s", "Failed to launch game: %s"}},
      {"ons_missing", {"未找到 onsyuri(ONS 引擎),请先构建 onsyuri 或设置 KIRISAME_ONSYURI 环境变量。",
                       "Could not find onsyuri (ONS engine). Build onsyuri or set KIRISAME_ONSYURI."}},
      {"engine_label", {"引擎", "Engine"}},
      {"engine_kiri", {"KiriKiri(krkr2)", "KiriKiri (krkr2)"}},
      {"engine_ons", {"ONS(ONScripter-yuri)", "ONS (ONScripter-yuri)"}},
      {"add_game_title", {"添加游戏", "Add Game"}},
      {"add_pick_folder", {"选择游戏目录…", "Choose game folder…"}},
      {"add_pick_xp3", {"选择 XP3 文件…", "Choose XP3 file…"}},
      {"add_none_selected", {"尚未选择游戏目录或 XP3 文件", "No game folder or XP3 file selected"}},
      {"add_search_label", {"VNDB 搜索", "VNDB search"}},
      {"add_search_hint", {"输入名称搜索,选定后自动补全封面与介绍", "Search by name; picking a result fills cover and description"}},
      {"add_search", {"搜索", "Search"}},
      {"add_skip", {"暂不匹配,直接添加", "Add without metadata"}},
      {"add_done", {"已添加到游戏库", "Added to the library"}},
      {"add_exists", {"该游戏已在库中", "This game is already in the library"}},
      {"searching", {"搜索中…", "Searching…"}},
      {"no_results", {"没有匹配结果", "No results"}},
      {"select_result", {"选定", "Select"}},
      {"cover_failed", {"封面下载失败", "Cover download failed"}},
      {"sync_none", {"没有发现需要同步的存档", "No save files to sync"}},
      {"sync_uploaded", {"已上传 %d 个文件", "Uploaded %d file(s)"}},
      {"sync_downloaded", {"已下载 %d 个文件", "Downloaded %d file(s)"}},
      {"sync_conflict", {"冲突:%s(%s)", "Conflict: %s (%s)"}},
      {"sync_failed", {"同步失败:%s", "Sync failed: %s"}},
      {"sync_running", {"正在同步…", "Syncing…"}},
      {"hours_short", {"%g 小时", "%g h"}},
      {"minutes_short", {"%d 分钟", "%d min"}},
      {"game_running", {"游戏正在运行", "A game is running"}},
      {"game_details", {"详细信息", "Details"}},
      {"batch_import", {"批量导入", "Batch import"}},
      {"batch_pick_folder", {"选择扫描目录…", "Choose folder to scan…"}},
      {"batch_found", {"找到 %d 个新游戏", "Found %d new game(s)"}},
      {"batch_none", {"没有发现新游戏", "No new games found"}},
      {"import_selected", {"导入所选", "Import selected"}},
      {"batch_imported", {"已导入 %d 个游戏,正在自动匹配 VNDB…", "Imported %d game(s); auto-matching VNDB…"}},
      {"batch_match_done", {"VNDB 自动匹配完成", "VNDB auto-match finished"}},
      {"vndb_refresh_title", {"刷新 VNDB 数据?", "Refresh VNDB data?"}},
      {"vndb_refresh_body", {"标题语言已更改。是否重新获取所有已匹配游戏的 VNDB 数据以更新标题?",
                             "Title language changed. Re-fetch VNDB data for all matched games to update titles?"}},
      {"refresh", {"刷新", "Refresh"}},
      {"vndb_refresh_done", {"VNDB 数据刷新完成", "VNDB data refresh finished"}},
      {"meta_source", {"元数据来源", "Metadata source"}},
      {"meta_source_vndb", {"VNDB(介绍/多语言/标签)", "VNDB (description/multi-language)"}},
      {"meta_source_touchgal", {"TouchGal(中文名/评分/标签)", "TouchGal (Chinese titles/rating)"}},
      {"open_touchgal", {"在 TouchGal 打开", "Open in TouchGal"}},
      {"meta_refresh_title", {"刷新元数据?", "Refresh metadata?"}},
      {"meta_refresh_body", {"元数据来源已更改。是否按新来源重新获取所有游戏的元数据(名称/评分/标签/封面)?",
                             "Metadata source changed. Re-fetch metadata (names/ratings/tags/covers) for all games from the new source?"}},
      {"meta_refresh_done", {"元数据刷新完成", "Metadata refresh finished"}},
      {"storage", {"存储", "Storage"}},
      {"cover_cache", {"封面缓存", "Cover cache"}},
      {"clear_cover_cache", {"清除", "Clear"}},
      {"cache_cleared", {"封面缓存已清除,将按需重新下载", "Cover cache cleared; covers re-download on demand"}},
      {"open_log", {"查看日志", "View log"}},
      {"error", {"错误", "Error"}},
  };
  return kTable;
}
// clang-format on

bool g_chinese = [] {
  const char *lang = std::getenv("LC_ALL");
  if (!lang || !*lang) lang = std::getenv("LC_MESSAGES");
  if (!lang || !*lang) lang = std::getenv("LANG");
  std::string s = lang ? lang : "";
  return s.rfind("zh", 0) == 0;
}();

} // namespace

void setLanguage(const std::string &lang) {
  if (lang.empty()) {
    g_chinese = [] {
      const char *l = std::getenv("LANG");
      std::string s = l ? l : "";
      return s.rfind("zh", 0) == 0;
    }();
  } else {
    g_chinese = lang.rfind("zh", 0) == 0;
  }
}

const char *tr(const char *key) {
  auto it = table().find(key);
  if (it == table().end()) return key;
  return g_chinese ? it->second.zh : it->second.en;
}

std::string systemLanguage() {
  const char *lang = getenv("LC_ALL");
  if (!lang || !*lang) lang = getenv("LC_MESSAGES");
  if (!lang || !*lang) lang = getenv("LANG");
  std::string s = lang ? lang : "";
  // "zh_CN.UTF-8" -> "zh"; region decides simplified vs traditional.
  const size_t at = s.find('.');
  if (at != std::string::npos) s = s.substr(0, at);
  const size_t at2 = s.find('@');
  if (at2 != std::string::npos) s = s.substr(0, at2);
  if (s.rfind("zh", 0) == 0) {
    if (s.find("TW") != std::string::npos || s.find("HK") != std::string::npos ||
        s.find("MO") != std::string::npos || s.find("Hant") != std::string::npos)
      return "zh-Hant";
    return "zh-Hans";
  }
  if (s.rfind("ja", 0) == 0) return "ja";
  if (s.rfind("en", 0) == 0) return "en";
  return "";
}

} // namespace kr2lib
