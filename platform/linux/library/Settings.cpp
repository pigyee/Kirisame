// SPDX-License-Identifier: AGPL-3.0-only
#include "Settings.hpp"

#include "Database.hpp"

#include <adwaita.h>

#include <cstdio>

namespace kr2lib {

Settings &Settings::instance() {
  static Settings s;
  return s;
}

std::string Settings::get(const std::string &key, const std::string &def) const {
  return Database::instance().setting(key, def);
}

void Settings::set(const std::string &key, const std::string &value) {
  Database::instance().setSetting(key, value);
}

bool Settings::getBool(const std::string &key, bool def) const {
  return Database::instance().settingBool(key, def);
}

void Settings::setBool(const std::string &key, bool v) { Database::instance().setSettingBool(key, v); }

std::string Settings::webdavBase() const {
  std::string base = get(keys::kWebdavBase, "kirisame-saves");
  while (!base.empty() && (base.front() == '/' || base.front() == ' ')) base.erase(base.begin());
  while (!base.empty() && (base.back() == '/' || base.back() == ' ')) base.pop_back();
  return base.empty() ? "kirisame-saves" : base;
}

void Settings::defaultWindowSize(int &w, int &h) const {
  w = 1280;
  h = 720;
  const std::string s = get(keys::kDefaultSize, "");
  if (s.empty()) return;
  int tw = 0, th = 0;
  if (std::sscanf(s.c_str(), "%dx%d", &tw, &th) == 2 && tw >= 320 && th >= 240) {
    w = tw;
    h = th;
  }
}

void applyTheme() {
  AdwStyleManager *sm = adw_style_manager_get_default();
  const std::string theme = Settings::instance().get(keys::kTheme, "system");
  if (theme == "light")
    adw_style_manager_set_color_scheme(sm, ADW_COLOR_SCHEME_FORCE_LIGHT);
  else if (theme == "dark")
    adw_style_manager_set_color_scheme(sm, ADW_COLOR_SCHEME_FORCE_DARK);
  else
    adw_style_manager_set_color_scheme(sm, ADW_COLOR_SCHEME_DEFAULT);
}

} // namespace kr2lib
