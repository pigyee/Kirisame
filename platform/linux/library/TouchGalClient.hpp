// SPDX-License-Identifier: AGPL-3.0-only
// TouchGal (https://www.touchgal.ink) metadata client.
//
// Endpoint: POST /api/search (KunGal framework).  The site sits behind
// Cloudflare, so requests carry browser-like headers; results return Chinese
// names, AVIF banners, a 0-10 rating and type/language/platform tags.
// Entries are normalized into VndbEntry with id = "tg:<unique_id>".
#pragma once

#include <string>
#include <vector>

#include "VndbClient.hpp"

namespace kr2lib {

class TouchGalClient {
public:
  // Title-search. @p error carries the last transport/HTTP failure.
  static std::vector<VndbEntry> search(const std::string &query, int limit,
                                       std::string *error = nullptr);

  // Human-facing page URL for a "tg:<unique_id>" entry id; empty for others.
  static std::string pageUrl(const VndbEntry &e);
};

} // namespace kr2lib
