// SPDX-License-Identifier: AGPL-3.0-only
// SQLite-backed library database for the GTK4 game library app.
// Lives in $XDG_DATA_HOME/kirisame/library/library.db (the engine already
// uses ~/.local/share/kirisame for crash logs and legacy migration).
#pragma once

#include <cstdint>
#include <optional>
#include <string>
#include <vector>

struct sqlite3;

namespace kr2lib {

enum class GameStatus : int { kNotStarted = 0, kPlaying = 1, kFinished = 2, kOnHold = 3 };

struct Game {
  int64_t id = 0;
  std::string path; // game folder or .xp3 file, absolute
  std::string name;
  std::string originalName;
  std::string vndbId; // "v123", empty when unmatched
  // Accessors keep call sites symmetric with the other string fields.
  const std::string &getVndbId() const { return vndbId; }
  void setVndbId(const std::string &s) { vndbId = s; }
  std::string coverPath;  // local file path, empty when none
  std::string coverUrl;   // source URL; enables lazy cover re-download
  std::string description;
  double rating = 0.0; // VNDB 0-10
  int votecount = 0;
  std::string developer;
  std::string released; // date string "2004-04-28"
  int lengthMinutes = 0;
  std::string tagsJson; // JSON array of strings
  int status = static_cast<int>(GameStatus::kNotStarted);
  int64_t addedAt = 0;
  int64_t lastPlayed = 0;
  int64_t totalSeconds = 0;
  int winW = 1280;
  int winH = 720;
  int fullscreen = 0;
  // Engine used to launch this game: -1 auto-detect, 0 KiriKiri (krkr2),
  // 1 ONS (onsyuri). Filled in when the game is added.
  int engine = -1;
  std::string savePatterns; // comma/newline separated globs; empty = defaults
};

struct Session {
  int64_t id = 0;
  int64_t gameId = 0;
  int64_t startedAt = 0;
  int64_t endedAt = 0; // 0 = still running
  int64_t seconds = 0;
};

struct SyncEntry {
  std::string relPath;
  int64_t localMtime = 0;
  int64_t remoteMtime = 0;
  int64_t size = 0;
};

class Database {
public:
  static Database &instance();

  // Opens (and migrates) the database; throws std::runtime_error on failure.
  void open(const std::string &path);
  bool isOpen() const { return db_ != nullptr; }

  // --- games -------------------------------------------------------------
  std::vector<Game> listGames(const std::string &query = "", int statusFilter = -1,
                              const std::string &sort = "recent") const;
  std::optional<Game> gameById(int64_t id) const;
  std::optional<Game> gameByPath(const std::string &path) const;
  int64_t addGame(const Game &g); // returns new id
  void updateGame(const Game &g);
  void removeGame(int64_t id);
  void addPlaytime(int64_t gameId, int64_t seconds, int64_t finishedAt);
  void resetCoverPaths(); // cache clear: forget local cover files
  void markPlaying(int64_t gameId); // status NotStarted -> Playing at launch

  // --- sessions ----------------------------------------------------------
  int64_t startSession(int64_t gameId, int64_t startedAt);
  void updateSession(int64_t id, int64_t seconds, int64_t endedAt);
  void endSession(int64_t id, int64_t seconds, int64_t endedAt);
  void closeOrphanSessions(int64_t endedAt); // library crashed mid-session
  std::vector<Session> sessionsForGame(int64_t gameId, int limit = 20) const;
  std::vector<Session> recentSessions(int limit = 50) const;
  int64_t totalSecondsSince(int64_t sinceEpoch) const; // stats week/month

  // --- sync state --------------------------------------------------------
  std::vector<SyncEntry> syncEntries(int64_t gameId) const;
  void putSyncEntry(int64_t gameId, const SyncEntry &e);
  void removeSyncEntries(int64_t gameId);

  // --- key/value settings ------------------------------------------------
  std::string setting(const std::string &key, const std::string &def = "") const;
  void setSetting(const std::string &key, const std::string &value);
  bool settingBool(const std::string &key, bool def) const;
  void setSettingBool(const std::string &key, bool v);

  Database(const Database &) = delete;
  Database &operator=(const Database &) = delete;

private:
  Database() = default;
  ~Database();
  sqlite3 *db_ = nullptr;
};

} // namespace kr2lib
