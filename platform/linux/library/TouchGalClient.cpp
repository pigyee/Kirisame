// SPDX-License-Identifier: AGPL-3.0-only
#include "TouchGalClient.hpp"

#include "Http.hpp"
#include "Settings.hpp"

#include "rapidjson/document.h"
#include "rapidjson/writer.h"
#include "rapidjson/stringbuffer.h"

#include <chrono>
#include <thread>

namespace kr2lib {

namespace {

// Primary domain (.ink) plus fallbacks; deployments have moved between TLDs.
const char *kHosts[] = {"https://www.touchgal.ink", "https://www.touchgal.top"};

// The API sits behind Cloudflare; browsers and same-origin fetches pass, so
// mirror the browser request signature (as the site's own frontend does).
void addBrowserHeaders(HttpRequest &req, const std::string &host) {
  req.headers.push_back("Accept: application/json, text/plain, */*");
  req.headers.push_back("Referer: " + host + "/");
  req.headers.push_back("Origin: " + host);
  req.headers.push_back("x-requested-with: kun-fetch");
  req.headers.push_back("Cookie: kun-patch-setting-store|state|data|kunNsfwEnable=sfw");
}

std::string buildBody(const std::string &query, int limit) {
  // queryString is a JSON-encoded string containing the filter array.
  const std::string filter =
      std::string("[{\"type\":\"keyword\",\"name\":\"") + jsonEscape(query) + "\"}]";
  rapidjson::StringBuffer sb;
  rapidjson::Writer<rapidjson::StringBuffer> w(sb);
  w.StartObject();
  w.Key("queryString");
  w.String(filter.c_str());
  w.Key("limit");
  w.Int(limit);
  w.Key("searchOption");
  w.StartObject();
  w.Key("searchInIntroduction");
  w.Bool(true);
  w.Key("searchInAlias");
  w.Bool(true);
  w.Key("searchInTag");
  w.Bool(true);
  w.EndObject();
  w.Key("page");
  w.Int(1);
  w.Key("selectedType");
  w.String("all");
  w.Key("selectedLanguage");
  w.String("all");
  w.Key("selectedPlatform");
  w.String("all");
  w.Key("sortField");
  w.String("resource_update_time");
  w.Key("sortOrder");
  w.String("desc");
  w.Key("selectedYears");
  w.StartArray();
  w.String("all");
  w.EndArray();
  w.Key("selectedMonths");
  w.StartArray();
  w.String("all");
  w.EndArray();
  w.EndObject();
  return sb.GetString();
}

VndbEntry parseEntry(const rapidjson::Value &g) {
  VndbEntry e;
  auto strField = [&](const char *key) -> std::string {
    const auto it = g.FindMember(key);
    return it != g.MemberEnd() && it->value.IsString() ? it->value.GetString() : "";
  };
  // Deployments differ between snake_case and camelCase ids.
  std::string uid = strField("unique_id");
  if (uid.empty()) uid = strField("uniqueId");
  e.id = "tg:" + uid;
  e.title = strField("name");
  e.coverUrl = strField("banner");
  const auto rs = g.FindMember("rating_stat");
  if (rs != g.MemberEnd() && rs->value.IsObject()) {
    const auto avg = rs->value.FindMember("avg_overall");
    if (avg != rs->value.MemberEnd() && avg->value.IsNumber())
      e.rating = avg->value.GetDouble(); // 0-10 scale, as displayed on the site
  }
  for (const char *key : {"type", "language", "platform"}) {
    const auto it = g.FindMember(key);
    if (it == g.MemberEnd() || !it->value.IsArray()) continue;
    for (const auto &t : it->value.GetArray()) {
      if (t.IsString() && *t.GetString()) e.tags.push_back(t.GetString());
    }
  }
  return e;
}

} // namespace

std::vector<VndbEntry> TouchGalClient::search(const std::string &query, int limit,
                                              std::string *error) {
  std::vector<VndbEntry> out;
  const std::string body = buildBody(query, limit);
  std::string lastError = "no connection";

  for (const char *host : kHosts) {
    HttpRequest req;
    req.url = std::string(host) + "/api/search";
    req.method = "POST";
    req.body = body;
    req.headers.push_back("Content-Type: application/json");
    req.timeoutSeconds = 20;
    addBrowserHeaders(req, host);
    const HttpResponse resp = httpPerform(req);
    if (resp.code == 403) {
      // Cloudflare challenge: try the next mirror.
      lastError = "blocked by Cloudflare (403)";
      continue;
    }
    if (!resp.ok()) {
      lastError = resp.code == 0 ? resp.error
                                 : "HTTP " + std::to_string(resp.code);
      continue;
    }
    rapidjson::Document doc;
    doc.Parse(resp.body.c_str());
    if (doc.HasParseError() || !doc.IsObject() || !doc.HasMember("galgames")) {
      lastError = "unexpected TouchGal response";
      continue;
    }
    for (const auto &g : doc["galgames"].GetArray()) {
      if (g.IsObject()) out.push_back(parseEntry(g));
    }
    return out;
  }
  if (error) *error = lastError;
  return out;
}

std::string TouchGalClient::pageUrl(const VndbEntry &e) {
  const std::string &id = e.id;
  if (id.rfind("tg:", 0) != 0) return "";
  return "https://www.touchgal.ink/galgame/" + id.substr(3);
}

} // namespace kr2lib
