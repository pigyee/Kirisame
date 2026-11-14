// SPDX-License-Identifier: AGPL-3.0-only
// Save-data cloud sync over WebDAV. File-level, mtime-based, newer-wins.
// KiriKiri games write saves inside the game folder (see LinuxUtils.cpp:
// TVPCheckStartupPath comment), so syncing is per-game-directory.
#pragma once

#include <cstdint>
#include <functional>
#include <string>
#include <vector>

namespace kr2lib {

struct Game;
struct SyncLog {
  std::vector<std::string> messages; // human-readable progress/conflicts
};

class SyncService {
public:
  // Default per-game save scope when savePatterns is empty.
  static std::string defaultPatterns();

  // Top-level entries of the game folder matching the scope patterns.
  static std::vector<std::string> collectRelativePaths(const Game &game);

  enum class Direction { kUpload, kDownload };

  // Runs fully on the calling thread (use runAsync). Progress/errors are
  // appended to @p log; returns the number of transferred files.
  static int sync(const Game &game, Direction dir, SyncLog &log);

  // Convenience: async wrapper; @p done runs on the main thread.
  static void syncAsync(const Game &game, Direction dir,
                        const std::function<void(bool ok, int transferred, SyncLog log)> &done);
};

} // namespace kr2lib
