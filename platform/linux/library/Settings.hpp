// SPDX-License-Identifier: AGPL-3.0-only
// Typed accessors over the settings table plus shared key names.
#pragma once

#include <string>

namespace kr2lib {

// Setting keys (see SettingsPage for the UI and Database for storage).
namespace keys {
inline constexpr const char *kTheme = "theme"; // "system" | "light" | "dark"
inline constexpr const char *kVndbToken = "vndb_token";
inline constexpr const char *kVndbLang = "vndb_lang"; // "" | zh-Hans | zh | ja | en
inline constexpr const char *kVndbNsfwHide = "vndb_nsfw_hide";
inline constexpr const char *kWebdavUrl = "webdav_url";
inline constexpr const char *kWebdavUser = "webdav_user";
inline constexpr const char *kWebdavPass = "webdav_pass";
inline constexpr const char *kWebdavBase = "webdav_base"; // default "kirisame-saves"
inline constexpr const char *kAutoUploadOnExit = "auto_upload_exit";
inline constexpr const char *kDefaultSize = "default_size"; // "1280x720"
inline constexpr const char *kDefaultFullscreen = "default_fullscreen";
inline constexpr const char *kMetaSource = "meta_source"; // "vndb" | "touchgal"
} // namespace keys

class Settings {
public:
  static Settings &instance();

  std::string get(const std::string &key, const std::string &def = "") const;
  void set(const std::string &key, const std::string &value);
  bool getBool(const std::string &key, bool def) const;
  void setBool(const std::string &key, bool v);

  // WebDAV base folder name (never empty; "kirisame-saves" fallback).
  std::string webdavBase() const;

  // Parsed default window size; falls back to 1280x720.
  void defaultWindowSize(int &w, int &h) const;
};

// Applies keys::kTheme to Adw.StyleManager (light/dark/inherit).
void applyTheme();

} // namespace kr2lib
