// SPDX-License-Identifier: AGPL-3.0-only
// VNDB "kana" API client (https://api.vndb.org/kana).
// Data comes from VNDB.org under its Data License (non-commercial use).
#pragma once

#include <functional>
#include <optional>
#include <string>
#include <vector>

#include "Database.hpp"

namespace kr2lib {

struct VndbEntry {
  std::string id;      // "v17"
  std::string title;   // main title (original language / romanized)
  std::string localizedTitle; // preferred-language title, empty when none
  std::string coverUrl;
  int coverSexual = 0; // 0 safe, 1 suggestive, 2 explicit
  std::string description;
  double rating = 0.0; // normalized to a 0-10 scale
  int votecount = 0;
  std::string developer;
  std::string released; // "2004-04-28"
  int lengthMinutes = 0;
  std::vector<std::string> tags;
};

class VndbClient {
public:
  // Title-search via the "search" filter sorted by searchrank.
  static std::vector<VndbEntry> search(const std::string &query, int limit,
                                       std::string *error = nullptr);

  // Exact lookup by VNDB id ("v17").
  static std::optional<VndbEntry> byId(const std::string &id, std::string *error = nullptr);

  // The best display title for an entry given the stored language preference.
  static std::string displayTitle(const VndbEntry &e);

  // Applies entry metadata to a game record and starts the async cover
  // download (skipped when the NSFW setting suppresses a sensitive cover or
  // the entry has no cover URL).  @p coverDone runs on the main thread with
  // the local cover path ("" on failure or when skipped).  The caller is
  // responsible for persisting the game and refreshing the UI.
  static void applyToGame(Game &g, const VndbEntry &e,
                          const std::function<void(const std::string &)> &coverDone);
};

} // namespace kr2lib
