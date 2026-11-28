// SPDX-License-Identifier: AGPL-3.0-only
// Save-data cloud sync over WebDAV. The save scope is packed into a single
// "saves.tar" per game and uploaded to "<base>/<vndb-id>/saves.tar" (games
// without a VNDB match keep the internal id with a "g" prefix, so they never
// collide with legacy numeric folders from the old per-file layout).
// KiriKiri games write saves inside the game folder (see LinuxUtils.cpp:
// TVPCheckStartupPath comment), so the archive unpacks back into that folder.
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

  // Packs @p relPaths (relative to @p gameDir) into @p tarPath using the
  // system tar; relative names are preserved so unpacking restores the
  // directory tree (and file mtimes) inside the destination.
  static bool tarCreate(const std::string &gameDir, const std::vector<std::string> &relPaths,
                        const std::string &tarPath, std::string *error);
  // Unpacks @p tarPath into @p destDir.
  static bool tarExtract(const std::string &tarPath, const std::string &destDir,
                         std::string *error);

  enum class Direction { kUpload, kDownload };

  // Runs fully on the calling thread (use runAsync). Progress/errors are
  // appended to @p log; returns the number of transferred files (on download:
  // the files restored from the archive).
  static int sync(const Game &game, Direction dir, SyncLog &log);

  // Convenience: async wrapper; @p done runs on the main thread.
  static void syncAsync(const Game &game, Direction dir,
                        const std::function<void(bool ok, int transferred, SyncLog log)> &done);
};

} // namespace kr2lib
