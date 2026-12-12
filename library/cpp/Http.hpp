// SPDX-License-Identifier: AGPL-3.0-only
// Small libcurl wrapper plus helpers to run work off the GTK main thread.
#pragma once

#include <cstdint>
#include <functional>
#include <map>
#include <string>
#include <vector>

namespace kr2lib {

struct HttpRequest {
  std::string url;
  std::string method = "GET"; // any verb; PROPFIND/MKCOL/PUT included
  std::string body;
  std::vector<std::string> headers; // raw "Key: value" lines
  std::string user;                 // Basic auth; empty = none
  std::string password;
  long timeoutSeconds = 30;
  // Optional sink for binary responses (file downloads). When set, body stays empty.
  std::string downloadToPath;
};

struct HttpResponse {
  long code = 0; // HTTP status (or 0 on transport failure)
  std::string body;
  std::string error; // curl error text when code == 0
  bool ok() const { return code >= 200 && code < 300; }
};

// Synchronous request; call from a worker thread only.
HttpResponse httpPerform(const HttpRequest &req);

// Percent-encode a single URL path segment.
std::string urlEscape(const std::string &s);

// Escapes a text blob for embedding in JSON via rapidjson (unused when the
// Writer API is used; kept for simple hand-built payloads).
std::string jsonEscape(const std::string &s);

// --- threading helpers ---------------------------------------------------
// Runs fn on a detached worker thread. Exceptions are caught and swallowed
// (call sites marshal their own error reporting to the UI).
void runAsync(const std::function<void()> &fn);

// Marshals fn onto the GTK main thread (safe to call from any thread).
// The closure must not throw; it is invoked via g_idle_add and freed after.
void onMainThread(const std::function<void()> &fn);

// Reads a whole file (binary-safe); returns false when unreadable.
bool readFile(const std::string &path, std::string &out);

// Writes atomically (tmp + rename); returns false on failure.
bool writeFileAtomic(const std::string &path, const std::string &data);

} // namespace kr2lib
