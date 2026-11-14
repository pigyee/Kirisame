// SPDX-License-Identifier: AGPL-3.0-only
#include "CoverCache.hpp"

#include "Http.hpp"

#include <gdk-pixbuf/gdk-pixbuf.h>
#include <glib/gstdio.h>

#include <algorithm>
#include <cstdio>
#include <stdexcept>

namespace kr2lib {

namespace {

std::string coversDir() {
  const char *xdg = g_get_user_data_dir(); // $XDG_DATA_HOME or ~/.local/share
  return std::string(xdg) + "/kirisame/library/covers";
}

std::string sha1Hex(const std::string &in) {
  GChecksum *c = g_checksum_new(G_CHECKSUM_SHA1);
  g_checksum_update(c, reinterpret_cast<const guchar *>(in.data()),
                    static_cast<gssize>(in.size()));
  const gchar *hex = g_checksum_get_string(c);
  std::string out = hex ? hex : "unknown";
  g_checksum_free(c);
  return out;
}

// Downscales @p pb in place if it exceeds the cache limits.
GdkPixbuf *downscale(GdkPixbuf *pb) {
  const int w = gdk_pixbuf_get_width(pb);
  const int h = gdk_pixbuf_get_height(pb);
  if (w <= CoverCache::kMaxWidth && h <= CoverCache::kMaxHeight) return pb;
  const double scale = std::min(static_cast<double>(CoverCache::kMaxWidth) / w,
                                static_cast<double>(CoverCache::kMaxHeight) / h);
  const int nw = std::max(1, static_cast<int>(w * scale));
  const int nh = std::max(1, static_cast<int>(h * scale));
  GdkPixbuf *scaled = gdk_pixbuf_scale_simple(pb, nw, nh, GDK_INTERP_BILINEAR);
  g_object_unref(pb);
  return scaled ? scaled : pb; // fall back to the original when scaling fails
}

} // namespace

void CoverCache::init() {
  const std::string dir = coversDir();
  if (g_mkdir_with_parents(dir.c_str(), 0700) != 0)
    throw std::runtime_error("cannot create covers dir: " + dir);
}

void CoverCache::migrateExisting() {
  GError *dirErr = nullptr;
  GDir *d = g_dir_open(coversDir().c_str(), 0, &dirErr);
  if (dirErr) {
    g_error_free(dirErr);
    return;
  }
  const gchar *name;
  while ((name = g_dir_read_name(d)) != nullptr) {
    const std::string path = coversDir() + "/" + name;
    if (!g_file_test(path.c_str(), G_FILE_TEST_IS_REGULAR)) continue;
    GError *err = nullptr;
    GdkPixbuf *pb = gdk_pixbuf_new_from_file(path.c_str(), &err);
    if (err) {
      g_error_free(err);
      continue;
    }
    if (!pb) continue;
    const int w = gdk_pixbuf_get_width(pb);
    const int h = gdk_pixbuf_get_height(pb);
    if (w <= kMaxWidth && h <= kMaxHeight) {
      g_object_unref(pb);
      continue;
    }
    pb = downscale(pb);
    gdk_pixbuf_save(pb, path.c_str(), "jpeg", nullptr, "quality", "88", nullptr);
    g_object_unref(pb);
  }
  g_dir_close(d);
}

std::string CoverCache::pathFor(const std::string &url) {
  if (url.empty()) return "";
  return coversDir() + "/" + sha1Hex(url) + ".jpg";
}

void CoverCache::fetch(const std::string &url,
                       const std::function<void(const std::string &)> &done) {
  const std::string local = pathFor(url);
  if (local.empty()) {
    onMainThread([done]() { done(""); });
    return;
  }
  if (g_file_test(local.c_str(), G_FILE_TEST_EXISTS)) {
    onMainThread([done, local]() { done(local); });
    return;
  }
  runAsync([url, local, done]() {
    const std::string part = local + ".part";
    HttpRequest req;
    req.url = url;
    req.downloadToPath = part;
    req.timeoutSeconds = 30;
    const HttpResponse resp = httpPerform(req);

    bool ok = resp.ok();
    if (ok) {
      // Decode + downscale + normalize to JPEG so the grid never holds
      // multi-megabyte textures in memory.
      GError *err = nullptr;
      GdkPixbuf *pb = gdk_pixbuf_new_from_file(part.c_str(), &err);
      if (err) {
        g_error_free(err);
        ok = false;
      }
      if (ok && pb) {
        pb = downscale(pb);
        GError *saveErr = nullptr;
        ok = gdk_pixbuf_save(pb, local.c_str(), "jpeg", &saveErr, "quality", "88",
                             nullptr) != FALSE;
        if (saveErr) g_error_free(saveErr);
        g_object_unref(pb);
      } else if (pb) {
        g_object_unref(pb);
      }
      if (!ok) g_remove(local.c_str());
    }
    g_remove(part.c_str());
    const std::string result = ok ? local : std::string();
    onMainThread([done, result]() { done(result); });
  });
}

void CoverCache::clearCache() {
  GError *dirErr = nullptr;
  GDir *d = g_dir_open(coversDir().c_str(), 0, &dirErr);
  if (dirErr) {
    g_error_free(dirErr);
    return;
  }
  const gchar *name;
  while ((name = g_dir_read_name(d)) != nullptr) {
    const std::string path = coversDir() + "/" + name;
    if (g_file_test(path.c_str(), G_FILE_TEST_IS_REGULAR)) g_remove(path.c_str());
  }
  g_dir_close(d);
}

long long CoverCache::cacheSizeBytes() {
  long long total = 0;
  GError *dirErr = nullptr;
  GDir *d = g_dir_open(coversDir().c_str(), 0, &dirErr);
  if (dirErr) {
    g_error_free(dirErr);
    return 0;
  }
  const gchar *name;
  while ((name = g_dir_read_name(d)) != nullptr) {
    const std::string path = coversDir() + "/" + name;
    if (!g_file_test(path.c_str(), G_FILE_TEST_IS_REGULAR)) continue;
    GStatBuf st{};
    if (g_stat(path.c_str(), &st) == 0) total += st.st_size;
  }
  g_dir_close(d);
  return total;
}

} // namespace kr2lib
