// SPDX-License-Identifier: AGPL-3.0-only
// Metadata source dispatcher: routes searches to VNDB or TouchGal according
// to the "meta_source" setting.  Entries share the VndbEntry shape; TouchGal
// entries carry a "tg:" id prefix.
#pragma once

#include <optional>
#include <string>
#include <vector>

#include "VndbClient.hpp"

namespace kr2lib {

namespace MetaSource {

enum class Source { kVndb, kTouchGal };

// The currently configured source ("vndb" fallback for unknown values).
Source current();

inline bool usingTouchGal() { return current() == Source::kTouchGal; }

// Title search against the configured source.
std::vector<VndbEntry> search(const std::string &query, int limit,
                              std::string *error = nullptr);

// Human-facing page URL (VNDB or TouchGal) for an entry.
std::string pageUrl(const VndbEntry &e);

} // namespace MetaSource

} // namespace kr2lib
