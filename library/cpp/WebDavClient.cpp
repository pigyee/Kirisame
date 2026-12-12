// SPDX-License-Identifier: AGPL-3.0-only
#include "WebDavClient.hpp"

#include <curl/curl.h>
#include <libxml/parser.h>
#include <libxml/tree.h>

#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <ctime>

namespace kr2lib {

namespace {

// Resolves xmlNode content as text (handles empty nodes).
std::string nodeText(xmlNode *node) {
  if (!node || !node->children) return "";
  xmlChar *txt = xmlNodeGetContent(node);
  std::string out = txt ? reinterpret_cast<const char *>(txt) : "";
  xmlFree(txt);
  return out;
}

// Finds the first descendant with a matching (namespace-agnostic) local name.
xmlNode *findNode(xmlNode *root, const char *name) {
  for (xmlNode *n = root; n; n = n->next) {
    if (n->type == XML_ELEMENT_NODE && xmlStrEqual(BAD_CAST n->name, BAD_CAST name)) return n;
    if (xmlNode *found = findNode(n->children, name)) return found;
  }
  return nullptr;
}

void collectResponses(xmlNode *root, std::vector<xmlNode *> &out) {
  for (xmlNode *n = root; n; n = n->next) {
    if (n->type != XML_ELEMENT_NODE) continue;
    if (xmlStrEqual(BAD_CAST n->name, BAD_CAST "response")) out.push_back(n);
    collectResponses(n->children, out);
  }
}

// Server hrefs are percent-encoded; decode for comparisons with local paths.
std::string unescapeHref(const std::string &href) {
  CURL *c = curl_easy_init();
  if (!c) return href;
  int len = 0;
  char *out = curl_easy_unescape(c, href.c_str(), static_cast<int>(href.size()), &len);
  std::string result = out ? std::string(out, static_cast<size_t>(len)) : href;
  curl_free(out);
  curl_easy_cleanup(c);
  // Trailing slash marks directories on many servers; normalize it away.
  while (result.size() > 1 && result.back() == '/') result.pop_back();
  return result;
}

const char *kPropfindBody =
    "<?xml version=\"1.0\"?>"
    "<D:propfind xmlns:D=\"DAV:\"><D:prop>"
    "<D:resourcetype/><D:getcontentlength/><D:getlastmodified/>"
    "</D:prop></D:propfind>";

// Extracts the propfind response entries from a 207 multistatus body.
bool parsePropfind(const std::string &body, std::vector<WebDavClient::DavItem> &out) {
  xmlDoc *doc = xmlReadMemory(body.data(), static_cast<int>(body.size()), "propfind.xml", nullptr,
                              XML_PARSE_RECOVER | XML_PARSE_NOENT);
  if (!doc) return false;
  xmlNode *root = xmlDocGetRootElement(doc);
  std::vector<xmlNode *> responses;
  collectResponses(root, responses);
  for (xmlNode *resp : responses) {
    WebDavClient::DavItem item;
    xmlNode *href = findNode(resp, "href");
    if (href) item.path = unescapeHref(nodeText(href));
    xmlNode *prop = findNode(resp, "prop");
    if (prop) {
      xmlNode *lm = findNode(prop, "getlastmodified");
      if (lm) item.mtime = WebDavClient::parseHttpDate(nodeText(lm));
      xmlNode *cl = findNode(prop, "getcontentlength");
      if (cl) item.size = std::atoll(nodeText(cl).c_str());
      item.isDir = findNode(prop, "collection") != nullptr;
    }
    if (!item.path.empty()) out.push_back(std::move(item));
  }
  xmlFreeDoc(doc);
  return true;
}

} // namespace

WebDavClient::WebDavClient(std::string baseUrl, std::string user, std::string password)
    : user_(std::move(user)), password_(std::move(password)) {
  // Users often omit the scheme; assume https:// then.
  if (!baseUrl.empty() && baseUrl.find("://") == std::string::npos)
    baseUrl = "https://" + baseUrl;
  // Normalize: scheme://host/path/ with exactly one trailing slash.
  while (!baseUrl.empty() && (baseUrl.back() == '/' || baseUrl.back() == ' ')) baseUrl.pop_back();
  baseUrl_ = baseUrl + "/";
  // Keep the URL path portion ("/dav/") to convert server hrefs later.
  const size_t after = baseUrl_.find("://");
  const size_t slash = after == std::string::npos ? baseUrl_.find('/')
                                                  : baseUrl_.find('/', after + 3);
  basePath_ = slash == std::string::npos ? "/" : baseUrl_.substr(slash); // "/dav/"
}

long long WebDavClient::parseHttpDate(const std::string &rfc1123) {
  if (rfc1123.empty()) return 0;
  std::tm tm{};
  if (strptime(rfc1123.c_str(), "%a, %d %b %Y %H:%M:%S", &tm)) return (long long)timegm(&tm);
  if (strptime(rfc1123.c_str(), "%a %b %d %H:%M:%S %Y", &tm)) return (long long)timegm(&tm);
  return 0;
}

std::string WebDavClient::urlFor(const std::string &relPath) const {
  std::string out = baseUrl_;
  size_t start = 0;
  while (start < relPath.size()) {
    const size_t end = relPath.find('/', start);
    const std::string seg = relPath.substr(start, end == std::string::npos
                                                        ? std::string::npos
                                                        : end - start);
    if (!seg.empty()) out += urlEscape(seg);
    if (end == std::string::npos) break;
    // Preserve meaningful trailing slash only for the final empty segment.
    out += '/';
    start = end + 1;
  }
  // Drop the slash after the last real segment.
  if (!relPath.empty() && relPath.back() != '/' && out.back() == '/') out.pop_back();
  return out;
}

std::string WebDavClient::relFromHref(const std::string &href) const {
  std::string path = unescapeHref(href);
  // href is server-absolute ("/dav/kirisame-saves/1/..."); strip basePath_.
  if (path.rfind(basePath_, 0) == 0) path = path.substr(basePath_.size());
  else if (!path.empty() && path[0] == '/') path = path.substr(1);
  return path;
}

HttpResponse WebDavClient::raw(const std::string &url, const std::string &method,
                               const std::string &body,
                               const std::vector<std::string> &extraHeaders,
                               const std::string &sinkPath, long timeout) const {
  HttpRequest req;
  req.url = url;
  req.method = method;
  req.body = body;
  req.user = user_;
  req.password = password_;
  req.headers = extraHeaders;
  req.downloadToPath = sinkPath;
  req.timeoutSeconds = timeout;
  return httpPerform(req);
}

bool WebDavClient::testConnection(std::string *error) const {
  std::vector<DavItem> items;
  return list("", items, error);
}

bool WebDavClient::list(const std::string &dir, std::vector<DavItem> &out,
                        std::string *error) const {
  const std::string url = urlFor(dir);
  const HttpResponse resp = raw(url, "PROPFIND", kPropfindBody,
                                {"Depth: 1", "Content-Type: application/xml"}, "", 30);
  if (resp.code == 404) return true; // missing dir = empty listing
  if (!resp.ok() && resp.code != 207) {
    if (error) *error = "PROPFIND " + dir + ": HTTP " + std::to_string(resp.code) + " " + resp.error;
    return false;
  }
  if (!parsePropfind(resp.body, out)) {
    if (error) *error = "PROPFIND: cannot parse multistatus response";
    return false;
  }
  // Convert hrefs to base-relative paths and drop the directory's own entry.
  std::string dirNorm = dir;
  while (!dirNorm.empty() && dirNorm.back() == '/') dirNorm.pop_back();
  out.erase(std::remove_if(out.begin(), out.end(),
                           [this, &dirNorm](DavItem &it) {
                             it.path = relFromHref(it.path);
                             while (!it.path.empty() && it.path.back() == '/') it.path.pop_back();
                             return it.path == dirNorm;
                           }),
            out.end());
  return true;
}

bool WebDavClient::mkdirDeep(const std::string &path, std::string *error) const {
  // Create each ancestor; servers answer 405 (already exists) or 301, both
  // acceptable.  409 is NOT tolerated: it means an ancestor is missing, i.e.
  // a previous MKCOL silently failed — report it instead of hiding it.
  std::string acc;
  size_t start = 0;
  while (start < path.size()) {
    const size_t end = path.find('/', start);
    const std::string seg = path.substr(start, end == std::string::npos ? std::string::npos
                                                                        : end - start);
    if (!seg.empty()) {
      acc += "/" + seg;
      HttpResponse resp = raw(urlFor(acc), "MKCOL", "", {}, "", 20);
      if (!resp.ok() && resp.code != 405 && resp.code != 301) {
        // Some picky servers want a trailing slash on collections; retry once.
        resp = raw(urlFor(acc) + "/", "MKCOL", "", {}, "", 20);
        if (!resp.ok() && resp.code != 405 && resp.code != 301) {
          if (error)
            *error = "MKCOL " + acc + ": HTTP " + std::to_string(resp.code) + " " +
                     (resp.error.empty() ? resp.body.substr(0, 120) : resp.error);
          return false;
        }
      }
      acc += "/";
    }
    if (end == std::string::npos) break;
    start = end + 1;
  }
  return true;
}

bool WebDavClient::uploadFile(const std::string &localPath, const std::string &remotePath,
                              std::string *error) const {
  std::string data;
  if (!readFile(localPath, data)) {
    if (error) *error = "cannot read " + localPath;
    return false;
  }
  HttpRequest req;
  req.url = urlFor(remotePath);
  req.method = "PUT";
  req.body = data;
  req.user = user_;
  req.password = password_;
  req.headers.push_back("Content-Type: application/octet-stream");
  req.timeoutSeconds = 120;
  const HttpResponse resp = httpPerform(req);
  if (!resp.ok()) {
    if (error)
      *error = "PUT " + remotePath + ": HTTP " + std::to_string(resp.code) + " " + resp.error;
    return false;
  }
  return true;
}

bool WebDavClient::downloadFile(const std::string &remotePath, const std::string &localPath,
                                std::string *error) const {
  const HttpResponse resp = raw(urlFor(remotePath), "GET", "", {}, localPath + ".kr2dl", 120);
  if (!resp.ok()) {
    std::remove((localPath + ".kr2dl").c_str());
    if (error)
      *error = "GET " + remotePath + ": HTTP " + std::to_string(resp.code) + " " + resp.error;
    return false;
  }
  if (std::rename((localPath + ".kr2dl").c_str(), localPath.c_str()) != 0) {
    if (error) *error = "cannot move downloaded file to " + localPath;
    return false;
  }
  return true;
}

bool WebDavClient::refreshListing(const std::string &dir, std::string *error) const {
  const HttpResponse resp =
      raw(urlFor(dir), "PROPFIND", kPropfindBody, {"Depth: 0", "Refresh: true"}, "", 20);
  if (resp.ok() || resp.code == 207 || resp.code == 404) return true;
  if (error) *error = "PROPFIND " + dir + ": HTTP " + std::to_string(resp.code) + " " + resp.error;
  return false;
}

bool WebDavClient::remove(const std::string &remotePath, std::string *error) const {
  const HttpResponse resp = raw(urlFor(remotePath), "DELETE", "", {}, "", 30);
  if (!resp.ok() && resp.code != 404) {
    if (error)
      *error = "DELETE " + remotePath + ": HTTP " + std::to_string(resp.code) + " " + resp.error;
    return false;
  }
  return true;
}

} // namespace kr2lib
