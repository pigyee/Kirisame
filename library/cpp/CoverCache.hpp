// SPDX-License-Identifier: AGPL-3.0-only
// Downloads VNDB covers into ~/.local/share/kirisame/library/covers/.
// Covers are downscaled at cache time (VNDB originals reach 1000x1500 and
// several MB; the grid/detail pages only ever show a fraction of that).
#pragma once

#include <functional>
#include <string>

namespace kr2lib {

class CoverCache {
public:
  // Creates the covers directory; throws std::runtime_error when impossible.
  static void init();

  // One-time maintenance: downscale any cached cover that predates the
  // cache-time scaling (or came from an older build).  Runs on the calling
  // thread — call via runAsync after init().
  static void migrateExisting();

  // Local file path for @p url (stable, content-independent key = SHA-1 of
  // url; always .jpg — images are normalized to JPEG at cache time).
  // Returns "" when url is empty.
  static std::string pathFor(const std::string &url);

  // Downloaded covers are downscaled to fit within kMaxWidth x kMaxHeight.
  static constexpr int kMaxWidth = 320;
  static constexpr int kMaxHeight = 480;

  // Downloads (or returns already-cached) cover, downscales it, then invokes
  // @p done on the main thread with the local path ("" on failure). Network
  // and decode run off-thread.
  static void fetch(const std::string &url,
                    const std::function<void(const std::string &)> &done);

  // Deletes every cached cover file (games re-download lazily via coverUrl).
  static void clearCache();

  // Total size of the cache directory in bytes (0 when absent).
  static long long cacheSizeBytes();
};

} // namespace kr2lib
