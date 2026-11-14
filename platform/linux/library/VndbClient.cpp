// SPDX-License-Identifier: AGPL-3.0-only
#include "VndbClient.hpp"

#include "CoverCache.hpp"
#include "Http.hpp"
#include "I18n.hpp"
#include "Settings.hpp"

#include "rapidjson/document.h"

#include <chrono>
#include <mutex>
#include <thread>

namespace kr2lib {

namespace {

const char *kApiBase = "https://api.vndb.org/kana";
// Keep well under the documented 200-requests/5-minutes ceiling.
constexpr auto kMinInterval = std::chrono::milliseconds(1600);

std::mutex g_rateMutex;
std::chrono::steady_clock::time_point g_lastRequest;

void respectRateLimit() {
  std::lock_guard<std::mutex> lock(g_rateMutex);
  const auto now = std::chrono::steady_clock::now();
  const auto wait = kMinInterval - (now - g_lastRequest);
  if (wait > std::chrono::milliseconds(0)) std::this_thread::sleep_for(wait);
  g_lastRequest = std::chrono::steady_clock::now();
}

// VNDB descriptions use a small BBCode dialect; strip tags, keep text.
std::string stripBBCode(const std::string &in) {
  std::string out;
  out.reserve(in.size());
  for (size_t i = 0; i < in.size();) {
    if (in[i] == '[') {
      const size_t close = in.find(']', i);
      if (close != std::string::npos) {
        // Drop [url=...] style tags but keep their text; hide [spoiler] bodies.
        const std::string tag = in.substr(i + 1, close - i - 1);
        if (tag.rfind("spoiler", 0) == 0) {
          const size_t endTag = in.find("[/spoiler]", close);
          if (endTag == std::string::npos) break;
          i = endTag + 10;
        } else {
          i = close + 1;
        }
        continue;
      }
    }
    out += in[i++];
  }
  return out;
}

std::string buildFields() {
  return "id,title,titles{lang,title,main,official},aliases,"
         "image{url,sexual},released,rating,votecount,description,"
         "developers{name},length_minutes,tags{name,rating,spoiler}";
}

std::string pickTitle(const rapidjson::Value &titles, const std::string &prefLang) {
  if (!titles.IsArray()) return "";
  // Preference order: exact language match (official first), then the site
  // main flag, nothing else.
  for (int pass = 0; pass < 2; ++pass) {
    for (const auto &t : titles.GetArray()) {
      if (!t.IsObject()) continue;
      const auto lang = t.FindMember("lang");
      if (lang == t.MemberEnd() || !lang->value.IsString()) continue;
      const bool official = t.FindMember("official") != t.MemberEnd() && t["official"].IsBool()
                                ? t["official"].GetBool()
                                : false;
      if (pass == 0 && prefLang == lang->value.GetString() && official)
        return t.FindMember("title") != t.MemberEnd() && t["title"].IsString()
                   ? t["title"].GetString()
                   : "";
    }
    for (const auto &t : titles.GetArray()) {
      if (!t.IsObject()) continue;
      const auto lang = t.FindMember("lang");
      if (lang == t.MemberEnd() || !lang->value.IsString()) continue;
      if (pass == 1 && prefLang == lang->value.GetString())
        return t.FindMember("title") != t.MemberEnd() && t["title"].IsString()
                   ? t["title"].GetString()
                   : "";
    }
  }
  return "";
}

VndbEntry parseEntry(const rapidjson::Value &v) {
  VndbEntry e;
  if (const auto it = v.FindMember("id"); it != v.MemberEnd() && it->value.IsString())
    e.id = it->value.GetString();
  if (const auto it = v.FindMember("title"); it != v.MemberEnd() && it->value.IsString())
    e.title = it->value.GetString();
  // "auto" follows the system locale (zh_CN -> zh-Hans etc.).
  std::string prefLang = Settings::instance().get("vndb_lang", "auto");
  if (prefLang == "auto") prefLang = systemLanguage();
  if (const auto it = v.FindMember("titles"); it != v.MemberEnd())
    e.localizedTitle = pickTitle(it->value, prefLang);
  if (const auto it = v.FindMember("image"); it != v.MemberEnd() && it->value.IsObject()) {
    const auto &img = it->value;
    if (const auto u = img.FindMember("url"); u != img.MemberEnd() && u->value.IsString())
      e.coverUrl = u->value.GetString();
    if (const auto s = img.FindMember("sexual"); s != img.MemberEnd() && s->value.IsInt())
      e.coverSexual = s->value.GetInt();
  }
  if (const auto it = v.FindMember("description"); it != v.MemberEnd() && it->value.IsString())
    e.description = stripBBCode(it->value.GetString());
  if (const auto it = v.FindMember("rating"); it != v.MemberEnd() && it->value.IsNumber())
    e.rating = it->value.GetDouble() / 10.0; // kana returns 0-100
  if (const auto it = v.FindMember("votecount"); it != v.MemberEnd() && it->value.IsInt())
    e.votecount = it->value.GetInt();
  if (const auto it = v.FindMember("released"); it != v.MemberEnd() && it->value.IsString())
    e.released = it->value.GetString();
  if (const auto it = v.FindMember("length_minutes"); it != v.MemberEnd() && it->value.IsInt())
    e.lengthMinutes = it->value.GetInt();
  if (const auto it = v.FindMember("developers"); it != v.MemberEnd() && it->value.IsArray()) {
    std::string devs;
    for (const auto &d : it->value.GetArray()) {
      if (d.IsObject()) {
        const auto n = d.FindMember("name");
        if (n != d.MemberEnd() && n->value.IsString()) {
          if (!devs.empty()) devs += ", ";
          devs += n->value.GetString();
        }
      }
    }
    e.developer = devs;
  }
  if (const auto it = v.FindMember("tags"); it != v.MemberEnd() && it->value.IsArray()) {
    std::vector<std::string> tags;
    for (const auto &t : it->value.GetArray()) {
      if (!t.IsObject()) continue;
      const auto n = t.FindMember("name");
      const auto r = t.FindMember("rating");
      const auto sp = t.FindMember("spoiler");
      const double minRating = 2.0; // drop obscure tags
      if (n == t.MemberEnd() || !n->value.IsString()) continue;
      if (sp != t.MemberEnd() && sp->value.IsNumber() && sp->value.GetDouble() > 1) continue;
      if (r != t.MemberEnd() && r->value.IsNumber() && r->value.GetDouble() < minRating) continue;
      tags.push_back(n->value.GetString());
      if (tags.size() >= 12) break;
    }
    e.tags = std::move(tags);
  }
  return e;
}

std::optional<VndbEntry> queryOne(const std::string &requestBody, std::string *error) {
  const std::string token = Settings::instance().get("vndb_token", "");
  for (int attempt = 0; attempt < 2; ++attempt) {
    respectRateLimit();
    HttpRequest req;
    req.url = std::string(kApiBase) + "/vn";
    req.method = "POST";
    req.body = requestBody;
    req.headers.push_back("Content-Type: application/json");
    if (!token.empty()) req.headers.push_back("Authorization: Token " + token);
    req.timeoutSeconds = 20;
    const HttpResponse resp = httpPerform(req);
    if (resp.code == 429) {
      // Documented throttle: wait and retry once.
      std::this_thread::sleep_for(std::chrono::seconds(30));
      continue;
    }
    if (!resp.ok()) {
      if (error) {
        if (resp.code == 0) *error = resp.error;
        else *error = "HTTP " + std::to_string(resp.code) + ": " + resp.body.substr(0, 200);
      }
      return std::nullopt;
    }
    rapidjson::Document doc;
    doc.Parse(resp.body.c_str());
    if (doc.HasParseError() || !doc.IsObject() || !doc.HasMember("results")) {
      if (error) *error = "unexpected VNDB response";
      return std::nullopt;
    }
    const auto &results = doc["results"];
    if (!results.IsArray() || results.Empty()) return std::nullopt;
    return parseEntry(results[0]);
  }
  if (error) *error = "VNDB rate limited";
  return std::nullopt;
}

std::string makeQueryBody(const std::string &filterJson, int limit) {
  return std::string("{\"filters\":") + filterJson + ",\"fields\":\"" + buildFields() +
         "\",\"sort\":\"searchrank\",\"results\":" + std::to_string(limit) + "}";
}

} // namespace

std::vector<VndbEntry> VndbClient::search(const std::string &query, int limit,
                                          std::string *error) {
  std::vector<VndbEntry> out;
  const std::string body =
      makeQueryBody("[\"search\",\"=\",\"" + jsonEscape(query) + "\"]", limit);
  const std::string token = Settings::instance().get("vndb_token", "");
  for (int attempt = 0; attempt < 2; ++attempt) {
    respectRateLimit();
    HttpRequest req;
    req.url = std::string(kApiBase) + "/vn";
    req.method = "POST";
    req.body = body;
    req.headers.push_back("Content-Type: application/json");
    if (!token.empty()) req.headers.push_back("Authorization: Token " + token);
    req.timeoutSeconds = 20;
    const HttpResponse resp = httpPerform(req);
    if (resp.code == 429) {
      std::this_thread::sleep_for(std::chrono::seconds(30));
      continue;
    }
    if (!resp.ok()) {
      if (error) {
        if (resp.code == 0) *error = resp.error;
        else *error = "HTTP " + std::to_string(resp.code);
      }
      return out;
    }
    rapidjson::Document doc;
    doc.Parse(resp.body.c_str());
    if (doc.HasParseError() || !doc.IsObject() || !doc.HasMember("results")) {
      if (error) *error = "unexpected VNDB response";
      return out;
    }
    for (const auto &r : doc["results"].GetArray()) out.push_back(parseEntry(r));
    return out;
  }
  if (error) *error = "VNDB rate limited";
  return out;
}

std::optional<VndbEntry> VndbClient::byId(const std::string &id, std::string *error) {
  const std::string filter = "[\"id\",\"=\",\"" + jsonEscape(id) + "\"]";
  return queryOne(makeQueryBody(filter, 1), error);
}

std::string VndbClient::displayTitle(const VndbEntry &e) {
  return e.localizedTitle.empty() ? e.title : e.localizedTitle;
}

void VndbClient::applyToGame(Game &g, const VndbEntry &e,
                             const std::function<void(const std::string &)> &coverDone) {
  const std::string title = displayTitle(e);
  if (!title.empty()) g.name = title;
  g.originalName = e.title;
  g.setVndbId(e.id);
  g.coverUrl = e.coverUrl; // enables lazy re-download after a cache clear
  g.description = e.description;
  g.rating = e.rating;
  g.votecount = e.votecount;
  g.developer = e.developer;
  g.released = e.released;
  g.lengthMinutes = e.lengthMinutes;
  std::string tags = "[";
  for (size_t i = 0; i < e.tags.size(); ++i) {
    if (i) tags += ",";
    tags += "\"" + jsonEscape(e.tags[i]) + "\"";
  }
  tags += "]";
  g.tagsJson = tags;

  const bool nsfwHide = Settings::instance().getBool(keys::kVndbNsfwHide, false);
  if (!e.coverUrl.empty() && !(nsfwHide && e.coverSexual >= 1)) {
    const int64_t gameId = g.id;
    CoverCache::fetch(e.coverUrl, [gameId, coverDone](const std::string &coverPath) {
      if (!coverPath.empty()) {
        auto gg = Database::instance().gameById(gameId);
        if (gg && gg->coverPath.empty()) {
          gg->coverPath = coverPath;
          Database::instance().updateGame(*gg);
        }
      }
      if (coverDone) coverDone(coverPath);
    });
  } else if (coverDone) {
    coverDone("");
  }
}

} // namespace kr2lib
