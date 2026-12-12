// SPDX-License-Identifier: AGPL-3.0-only
#include "Http.hpp"

#include <curl/curl.h>
#include <gio/gio.h>

#include <cstdio>
#include <mutex>
#include <thread>
#include <unistd.h>
#include <utility>

namespace kr2lib {

namespace {

size_t writeToString(char *ptr, size_t size, size_t nmemb, void *userdata) {
  auto *body = static_cast<std::string *>(userdata);
  body->append(ptr, size * nmemb);
  return size * nmemb;
}

size_t writeToFile(char *ptr, size_t size, size_t nmemb, void *userdata) {
  auto *fp = static_cast<FILE *>(userdata);
  return fwrite(ptr, size, nmemb, fp) == size * nmemb ? size * nmemb : 0;
}

struct CurlInit {
  CurlInit() { curl_global_init(CURL_GLOBAL_DEFAULT); }
};

} // namespace

std::string urlEscape(const std::string &s) {
  static CurlInit init;
  CURL *c = curl_easy_init();
  std::string out;
  if (c) {
    char *e = curl_easy_escape(c, s.c_str(), static_cast<int>(s.size()));
    if (e) {
      out = e;
      curl_free(e);
    }
    curl_easy_cleanup(c);
  }
  return out;
}

std::string jsonEscape(const std::string &s) {
  std::string out;
  out.reserve(s.size() + 8);
  for (char ch : s) {
    switch (ch) {
    case '"': out += "\\\""; break;
    case '\\': out += "\\\\"; break;
    case '\n': out += "\\n"; break;
    case '\r': out += "\\r"; break;
    case '\t': out += "\\t"; break;
    default:
      if (static_cast<unsigned char>(ch) < 0x20) {
        char buf[8];
        std::snprintf(buf, sizeof(buf), "\\u%04x", ch);
        out += buf;
      } else {
        out += ch;
      }
    }
  }
  return out;
}

HttpResponse httpPerform(const HttpRequest &req) {
  static CurlInit init;
  HttpResponse resp;
  CURL *c = curl_easy_init();
  if (!c) {
    resp.error = "curl_easy_init failed";
    return resp;
  }

  FILE *fp = nullptr;
  if (!req.downloadToPath.empty()) {
    fp = std::fopen(req.downloadToPath.c_str(), "wb");
    if (!fp) {
      curl_easy_cleanup(c);
      resp.error = "cannot open " + req.downloadToPath;
      return resp;
    }
  }

  curl_easy_setopt(c, CURLOPT_URL, req.url.c_str());
  curl_easy_setopt(c, CURLOPT_TIMEOUT, req.timeoutSeconds);
  curl_easy_setopt(c, CURLOPT_FOLLOWLOCATION, 1L);
  curl_easy_setopt(c, CURLOPT_NOSIGNAL, 1L);
  curl_easy_setopt(c, CURLOPT_ACCEPT_ENCODING, ""); // transparent gzip/deflate
  // Some APIs (VNDB included) expect a descriptive UA.
  curl_easy_setopt(c, CURLOPT_USERAGENT, "Kirisame-Library/1.0");
  if (!req.user.empty()) {
    curl_easy_setopt(c, CURLOPT_HTTPAUTH, CURLAUTH_ANY);
    curl_easy_setopt(c, CURLOPT_USERNAME, req.user.c_str());
    curl_easy_setopt(c, CURLOPT_PASSWORD, req.password.c_str());
  }

  struct curl_slist *hdrs = nullptr;
  for (const auto &h : req.headers) hdrs = curl_slist_append(hdrs, h.c_str());

  if (!req.downloadToPath.empty()) {
    curl_easy_setopt(c, CURLOPT_WRITEFUNCTION, writeToFile);
    curl_easy_setopt(c, CURLOPT_WRITEDATA, fp);
  } else {
    curl_easy_setopt(c, CURLOPT_WRITEFUNCTION, writeToString);
    curl_easy_setopt(c, CURLOPT_WRITEDATA, &resp.body);
  }

  if (!req.body.empty()) {
    curl_easy_setopt(c, CURLOPT_POSTFIELDS, req.body.c_str());
    curl_easy_setopt(c, CURLOPT_POSTFIELDSIZE, static_cast<long>(req.body.size()));
  }
  if (req.method != "GET" && req.method != "POST") {
    curl_easy_setopt(c, CURLOPT_CUSTOMREQUEST, req.method.c_str());
  }

  curl_easy_setopt(c, CURLOPT_HTTPHEADER, hdrs);
  CURLcode rc = curl_easy_perform(c);
  if (rc == CURLE_OK) {
    curl_easy_getinfo(c, CURLINFO_RESPONSE_CODE, &resp.code);
  } else {
    resp.code = 0;
    resp.error = curl_easy_strerror(rc);
  }
  curl_slist_free_all(hdrs);
  if (fp) std::fclose(fp);
  curl_easy_cleanup(c);
  return resp;
}

// ------------------------------------------------------------------ threads

void runAsync(const std::function<void()> &fn) {
  std::thread([fn]() {
    try {
      fn();
    } catch (...) {
      // Worker errors are reported through onMainThread closures at call sites.
    }
  }).detach();
}

namespace {

// Trampoline for g_idle_add: owns a heap-allocated std::function.
int idleTrampoline(void *data) {
  auto *fn = static_cast<std::function<void()> *>(data);
  (*fn)();
  delete fn;
  return G_SOURCE_REMOVE;
}

} // namespace

void onMainThread(const std::function<void()> &fn) {
  g_idle_add_full(G_PRIORITY_DEFAULT_IDLE, idleTrampoline, new std::function<void()>(fn), nullptr);
}

// ----------------------------------------------------------------- fs utils

bool readFile(const std::string &path, std::string &out) {
  FILE *fp = std::fopen(path.c_str(), "rb");
  if (!fp) return false;
  char buf[64 * 1024];
  size_t n;
  out.clear();
  while ((n = std::fread(buf, 1, sizeof(buf), fp)) > 0) out.append(buf, n);
  std::fclose(fp);
  return true;
}

bool writeFileAtomic(const std::string &path, const std::string &data) {
  const std::string tmp = path + ".kr2libtmp";
  FILE *fp = std::fopen(tmp.c_str(), "wb");
  if (!fp) return false;
  bool ok = std::fwrite(data.data(), 1, data.size(), fp) == data.size();
  ok = std::fclose(fp) == 0 && ok;
  if (!ok) {
    std::remove(tmp.c_str());
    return false;
  }
  return std::rename(tmp.c_str(), path.c_str()) == 0;
}

} // namespace kr2lib
