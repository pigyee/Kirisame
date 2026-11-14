// SPDX-License-Identifier: AGPL-3.0-only
// Minimal WebDAV client (RFC 4918) over libcurl: enough for cloud save sync
// with Nextcloud / Jianguoyun / InfiniCLOUD style servers.
//
// Path convention: every method takes a path RELATIVE to the configured base
// URL (e.g. "kirisame-saves/1/savedata/save.dat"), and listings return
// base-relative paths the same way. Callers never deal with URL escaping.
#pragma once

#include <string>
#include <vector>

#include "Http.hpp"

namespace kr2lib {

class WebDavClient {
public:
  struct DavItem {
    std::string path; // base-relative path
    bool isDir = false;
    long long size = 0;
    long long mtime = 0; // unix epoch seconds
  };

  WebDavClient(std::string baseUrl, std::string user, std::string password);

  // Returns false and fills @p error on failure (non-2xx/207 or transport error).
  bool testConnection(std::string *error = nullptr) const;

  // Lists one directory (Depth: 1 PROPFIND). @p dir is base-relative.
  bool list(const std::string &dir, std::vector<DavItem> &out,
            std::string *error = nullptr) const;

  // MKCOL every missing ancestor of @p path (base-relative), then the path.
  bool mkdirDeep(const std::string &path, std::string *error = nullptr) const;

  bool uploadFile(const std::string &localPath, const std::string &remotePath,
                  std::string *error = nullptr) const;

  // Downloads to @p localPath (overwrites).
  bool downloadFile(const std::string &remotePath, const std::string &localPath,
                    std::string *error = nullptr) const;

  bool remove(const std::string &remotePath, std::string *error = nullptr) const;

  // PROPFIND (Depth 0) with AList/OpenList's "Refresh" header: asks the server
  // to drop its cached directory listing so a just-created folder becomes
  // visible to the next PUT.  Best-effort; safe to ignore the result.
  bool refreshListing(const std::string &dir, std::string *error = nullptr) const;

  // Public helper reused by tests: parses an RFC 1123 date to epoch seconds.
  static long long parseHttpDate(const std::string &rfc1123);

private:
  std::string urlFor(const std::string &relPath) const;
  // Converts a decoded href from the server into a base-relative path.
  std::string relFromHref(const std::string &href) const;
  HttpResponse raw(const std::string &url, const std::string &method, const std::string &body,
                   const std::vector<std::string> &extraHeaders, const std::string &sinkPath,
                   long timeout) const;

  std::string baseUrl_; // e.g. https://dav.jianguoyun.com/dav/ (with trailing slash)
  std::string basePath_; // URL path portion of baseUrl_, e.g. "/dav/"
  std::string user_;
  std::string password_;
};

} // namespace kr2lib
