// SPDX-License-Identifier: AGPL-3.0-only
// Minimal string-table i18n for the GTK4 library app (zh_CN / en).
// The engine has its own locale XML system (engine/krkr/core/environ/ConfigManager/
// LocaleConfigManager.cpp); this table only covers the library UI.
#pragma once

#include <string>

namespace kr2lib {

// Returns the translated string for @p key in the UI language detected from
// the environment at startup (zh_* -> Chinese, otherwise English).
const char *tr(const char *key);

// Force a language ("zh" / "en"); used by tests. Empty resets to detection.
void setLanguage(const std::string &lang);

// The system locale as a VNDB language code: "zh-Hans" / "zh-Hant" / "ja" /
// "en" / "" (unknown).  Used for the "follow system" title-language option.
std::string systemLanguage();

} // namespace kr2lib
