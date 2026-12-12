// SPDX-License-Identifier: AGPL-3.0-only
#include "MetaSource.hpp"

#include "Settings.hpp"
#include "TouchGalClient.hpp"

namespace kr2lib::MetaSource {

Source current() {
  return Settings::instance().get(keys::kMetaSource, "vndb") == "touchgal"
             ? Source::kTouchGal
             : Source::kVndb;
}

std::vector<VndbEntry> search(const std::string &query, int limit, std::string *error) {
  if (usingTouchGal()) return TouchGalClient::search(query, limit, error);
  return VndbClient::search(query, limit, error);
}

std::string pageUrl(const VndbEntry &e) {
  if (e.id.rfind("tg:", 0) == 0) return TouchGalClient::pageUrl(e);
  if (e.id.rfind("v", 0) == 0) return "https://vndb.org/" + e.id;
  return "";
}

} // namespace kr2lib::MetaSource
