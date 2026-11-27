// SPDX-License-Identifier: AGPL-3.0-only
#include "Database.hpp"

#include <sqlite3.h>

#include <stdexcept>

namespace kr2lib {

namespace {

void throwIf(bool bad, sqlite3 *db, const std::string &what) {
  if (bad)
    throw std::runtime_error(what + ": " + (db ? sqlite3_errmsg(db) : "database not open"));
}

std::string colText(sqlite3_stmt *st, int i) {
  const unsigned char *t = sqlite3_column_text(st, i);
  return t ? reinterpret_cast<const char *>(t) : "";
}

// Column order shared by every "SELECT ..." over the games table.
const char *kGameColumns =
    "id,path,name,original_name,vndb_id,cover_path,description,rating,votecount,"
    "developer,released,length_minutes,tags_json,status,added_at,last_played,"
    "total_seconds,win_w,win_h,fullscreen,save_patterns,cover_url,engine";

Game readGame(sqlite3_stmt *st) {
  const int64_t id = sqlite3_column_int64(st, 0);
  const std::string path = colText(st, 1);
  const std::string name = colText(st, 2);
  const std::string originalName = colText(st, 3);
  const std::string vndbId = colText(st, 4);
  const std::string coverPath = colText(st, 5);
  const std::string description = colText(st, 6);
  const double rating = sqlite3_column_double(st, 7);
  const int votecount = sqlite3_column_int(st, 8);
  const std::string developer = colText(st, 9);
  const std::string released = colText(st, 10);
  const int lengthMinutes = sqlite3_column_int(st, 11);
  const std::string tagsJson = colText(st, 12);
  const int status = sqlite3_column_int(st, 13);
  const int64_t addedAt = sqlite3_column_int64(st, 14);
  const int64_t lastPlayed = sqlite3_column_int64(st, 15);
  const int64_t totalSeconds = sqlite3_column_int64(st, 16);
  const int winW = sqlite3_column_int(st, 17);
  const int winH = sqlite3_column_int(st, 18);
  const int fullscreen = sqlite3_column_int(st, 19);
  const std::string savePatterns = colText(st, 20);
  const std::string coverUrl = colText(st, 21);
  const int engine = sqlite3_column_int(st, 22);
  Game g;
  g.id = id;
  g.path = path;
  g.name = name;
  g.originalName = originalName;
  g.setVndbId(vndbId);
  g.coverPath = coverPath;
  g.description = description;
  g.rating = rating;
  g.votecount = votecount;
  g.developer = developer;
  g.released = released;
  g.lengthMinutes = lengthMinutes;
  g.tagsJson = tagsJson;
  g.status = status;
  g.addedAt = addedAt;
  g.lastPlayed = lastPlayed;
  g.totalSeconds = totalSeconds;
  g.winW = winW;
  g.winH = winH;
  g.fullscreen = fullscreen;
  g.savePatterns = savePatterns;
  g.coverUrl = coverUrl;
  g.engine = engine;
  return g;
}

// Statement helper: prepares, binds nothing, and keeps error reporting uniform.
struct Stmt {
  sqlite3_stmt *st = nullptr;
  Stmt(sqlite3 *db, const char *sql) {
    int rc = sqlite3_prepare_v2(db, sql, -1, &st, nullptr);
    throwIf(rc != SQLITE_OK, db, std::string("prepare: ") + sql);
  }
  ~Stmt() { sqlite3_finalize(st); }
  Stmt(const Stmt &) = delete;
  Stmt &operator=(const Stmt &) = delete;
};

} // namespace

Database &Database::instance() {
  static Database inst;
  return inst;
}

Database::~Database() {
  if (db_) sqlite3_close(db_);
}

void Database::open(const std::string &path) {
  if (db_) return;
  int rc = sqlite3_open_v2(path.c_str(), &db_,
                           SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_FULLMUTEX,
                           nullptr);
  throwIf(rc != SQLITE_OK, db_, "sqlite3_open");
  sqlite3_busy_timeout(db_, 5000);
  static const char *kSchema = R"(
    PRAGMA journal_mode = WAL;
    CREATE TABLE IF NOT EXISTS games (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      path TEXT NOT NULL UNIQUE,
      name TEXT NOT NULL DEFAULT '',
      original_name TEXT NOT NULL DEFAULT '',
      vndb_id TEXT NOT NULL DEFAULT '',
      cover_path TEXT NOT NULL DEFAULT '',
      description TEXT NOT NULL DEFAULT '',
      rating REAL NOT NULL DEFAULT 0,
      votecount INTEGER NOT NULL DEFAULT 0,
      developer TEXT NOT NULL DEFAULT '',
      released TEXT NOT NULL DEFAULT '',
      length_minutes INTEGER NOT NULL DEFAULT 0,
      tags_json TEXT NOT NULL DEFAULT '[]',
      status INTEGER NOT NULL DEFAULT 0,
      added_at INTEGER NOT NULL DEFAULT 0,
      last_played INTEGER NOT NULL DEFAULT 0,
      total_seconds INTEGER NOT NULL DEFAULT 0,
      win_w INTEGER NOT NULL DEFAULT 1280,
      win_h INTEGER NOT NULL DEFAULT 720,
      fullscreen INTEGER NOT NULL DEFAULT 0,
      save_patterns TEXT NOT NULL DEFAULT '',
      cover_url TEXT NOT NULL DEFAULT '',
      engine INTEGER NOT NULL DEFAULT -1
    );
    CREATE TABLE IF NOT EXISTS sessions (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      game_id INTEGER NOT NULL,
      started_at INTEGER NOT NULL,
      ended_at INTEGER NOT NULL DEFAULT 0,
      seconds INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS idx_sessions_game ON sessions(game_id, started_at);
    CREATE TABLE IF NOT EXISTS sync_state (
      game_id INTEGER NOT NULL,
      rel_path TEXT NOT NULL,
      local_mtime INTEGER NOT NULL DEFAULT 0,
      remote_mtime INTEGER NOT NULL DEFAULT 0,
      size INTEGER NOT NULL DEFAULT 0,
      PRIMARY KEY (game_id, rel_path)
    );
    CREATE TABLE IF NOT EXISTS settings (
      key TEXT PRIMARY KEY,
      value TEXT NOT NULL DEFAULT ''
    );
  )";
  char *err = nullptr;
  rc = sqlite3_exec(db_, kSchema, nullptr, nullptr, &err);
  const std::string errmsg = err ? err : "";
  sqlite3_free(err);
  throwIf(rc != SQLITE_OK, db_, errmsg.empty() ? std::string("schema") : errmsg);
  // Migration for DBs created before cover_url/engine existed; "duplicate
  // column" means the database is already current.
  rc = sqlite3_exec(db_, "ALTER TABLE games ADD COLUMN cover_url TEXT NOT NULL DEFAULT ''",
                    nullptr, nullptr, &err);
  sqlite3_free(err);
  err = nullptr;
  rc = sqlite3_exec(db_, "ALTER TABLE games ADD COLUMN engine INTEGER NOT NULL DEFAULT -1",
                    nullptr, nullptr, &err);
  sqlite3_free(err);
  err = nullptr;
}

// ----------------------------------------------------------------- games

std::vector<Game> Database::listGames(const std::string &query, int statusFilter,
                                      const std::string &sort) const {
  throwIf(!db_, db_, "listGames");
  std::string orderBy = "last_played DESC, added_at DESC";
  if (sort == "added") orderBy = "added_at DESC";
  else if (sort == "name") orderBy = "name COLLATE NOCASE ASC";
  else if (sort == "rating") orderBy = "rating DESC, votecount DESC";
  else if (sort == "time") orderBy = "total_seconds DESC";

  std::string sql = std::string("SELECT ") + kGameColumns + " FROM games";
  if (!query.empty()) sql += " WHERE (name LIKE ?1 OR original_name LIKE ?1 OR vndb_id LIKE ?1)";
  if (statusFilter >= 0) sql += query.empty() ? " WHERE status = ?2" : " AND status = ?2";
  sql += " ORDER BY " + orderBy;
  Stmt s(db_, sql.c_str());
  if (!query.empty()) {
    const std::string like = "%" + query + "%";
    sqlite3_bind_text(s.st, 1, like.c_str(), -1, SQLITE_TRANSIENT);
  }
  if (statusFilter >= 0) sqlite3_bind_int(s.st, 2, statusFilter);
  std::vector<Game> out;
  while (sqlite3_step(s.st) == SQLITE_ROW) out.push_back(readGame(s.st));
  return out;
}

std::optional<Game> Database::gameById(int64_t id) const {
  throwIf(!db_, db_, "gameById");
  const std::string sql = std::string("SELECT ") + kGameColumns + " FROM games WHERE id = ?";
  Stmt s(db_, sql.c_str());
  sqlite3_bind_int64(s.st, 1, id);
  if (sqlite3_step(s.st) != SQLITE_ROW) return std::nullopt;
  return readGame(s.st);
}

std::optional<Game> Database::gameByPath(const std::string &path) const {
  throwIf(!db_, db_, "gameByPath");
  const std::string sql = std::string("SELECT ") + kGameColumns + " FROM games WHERE path = ?";
  Stmt s(db_, sql.c_str());
  sqlite3_bind_text(s.st, 1, path.c_str(), -1, SQLITE_TRANSIENT);
  if (sqlite3_step(s.st) != SQLITE_ROW) return std::nullopt;
  return readGame(s.st);
}

int64_t Database::addGame(const Game &g) {
  throwIf(!db_, db_, "addGame");
  Stmt s(db_,
         "INSERT INTO games(path,name,original_name,vndb_id,cover_path,description,rating,"
         "votecount,developer,released,length_minutes,tags_json,status,added_at,last_played,"
         "total_seconds,win_w,win_h,fullscreen,save_patterns,cover_url,engine)"
         " VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,0,0,0,0,0,?,?,?)");
  sqlite3_bind_text(s.st, 1, g.path.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 2, g.name.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 3, g.originalName.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 4, g.getVndbId().c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 5, g.coverPath.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 6, g.description.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_double(s.st, 7, g.rating);
  sqlite3_bind_int(s.st, 8, g.votecount);
  sqlite3_bind_text(s.st, 9, g.developer.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 10, g.released.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_int(s.st, 11, g.lengthMinutes);
  sqlite3_bind_text(s.st, 12, g.tagsJson.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_int(s.st, 13, g.status);
  sqlite3_bind_int64(s.st, 14, g.addedAt);
  sqlite3_bind_text(s.st, 15, g.savePatterns.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 16, g.coverUrl.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_int(s.st, 17, g.engine);
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "insert game");
  return sqlite3_last_insert_rowid(db_);
}

void Database::updateGame(const Game &g) {
  throwIf(!db_, db_, "updateGame");
  Stmt s(db_,
         "UPDATE games SET path=?,name=?,original_name=?,vndb_id=?,cover_path=?,description=?,"
         "rating=?,votecount=?,developer=?,released=?,length_minutes=?,tags_json=?,status=?,"
         "last_played=?,total_seconds=?,win_w=?,win_h=?,fullscreen=?,save_patterns=?,cover_url=?,"
         "engine=? WHERE id=?");
  sqlite3_bind_text(s.st, 1, g.path.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 2, g.name.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 3, g.originalName.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 4, g.getVndbId().c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 5, g.coverPath.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 6, g.description.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_double(s.st, 7, g.rating);
  sqlite3_bind_int(s.st, 8, g.votecount);
  sqlite3_bind_text(s.st, 9, g.developer.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 10, g.released.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_int(s.st, 11, g.lengthMinutes);
  sqlite3_bind_text(s.st, 12, g.tagsJson.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_int(s.st, 13, g.status);
  sqlite3_bind_int64(s.st, 14, g.lastPlayed);
  sqlite3_bind_int64(s.st, 15, g.totalSeconds);
  sqlite3_bind_int(s.st, 16, g.winW);
  sqlite3_bind_int(s.st, 17, g.winH);
  sqlite3_bind_int(s.st, 18, g.fullscreen);
  sqlite3_bind_text(s.st, 19, g.savePatterns.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 20, g.coverUrl.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_int(s.st, 21, g.engine);
  sqlite3_bind_int64(s.st, 22, g.id);
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "update game");
}

void Database::removeGame(int64_t id) {
  throwIf(!db_, db_, "removeGame");
  Stmt a(db_, "DELETE FROM sessions WHERE game_id = ?");
  sqlite3_bind_int64(a.st, 1, id);
  throwIf(sqlite3_step(a.st) != SQLITE_DONE, db_, "delete sessions");
  Stmt b(db_, "DELETE FROM sync_state WHERE game_id = ?");
  sqlite3_bind_int64(b.st, 1, id);
  throwIf(sqlite3_step(b.st) != SQLITE_DONE, db_, "delete sync_state");
  Stmt c(db_, "DELETE FROM games WHERE id = ?");
  sqlite3_bind_int64(c.st, 1, id);
  throwIf(sqlite3_step(c.st) != SQLITE_DONE, db_, "delete game");
}

void Database::addPlaytime(int64_t gameId, int64_t seconds, int64_t finishedAt) {
  throwIf(!db_, db_, "addPlaytime");
  Stmt s(db_, "UPDATE games SET total_seconds = total_seconds + ?, last_played = ?,"
              " status = CASE WHEN status = 0 THEN 1 ELSE status END WHERE id = ?");
  sqlite3_bind_int64(s.st, 1, seconds);
  sqlite3_bind_int64(s.st, 2, finishedAt);
  sqlite3_bind_int64(s.st, 3, gameId);
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "addPlaytime update");
}

// --------------------------------------------------------------- sessions

int64_t Database::startSession(int64_t gameId, int64_t startedAt) {
  throwIf(!db_, db_, "startSession");
  Stmt s(db_, "INSERT INTO sessions(game_id, started_at, ended_at, seconds) VALUES(?,?,0,0)");
  sqlite3_bind_int64(s.st, 1, gameId);
  sqlite3_bind_int64(s.st, 2, startedAt);
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "insert session");
  return sqlite3_last_insert_rowid(db_);
}

void Database::updateSession(int64_t id, int64_t seconds, int64_t endedAt) {
  throwIf(!db_, db_, "updateSession");
  Stmt s(db_, "UPDATE sessions SET seconds = ?, ended_at = ? WHERE id = ?");
  sqlite3_bind_int64(s.st, 1, seconds);
  sqlite3_bind_int64(s.st, 2, endedAt);
  sqlite3_bind_int64(s.st, 3, id);
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "update session");
}

void Database::endSession(int64_t id, int64_t seconds, int64_t endedAt) {
  updateSession(id, seconds, endedAt);
}

void Database::closeOrphanSessions(int64_t endedAt) {
  (void)endedAt; // open sessions already carry their last heartbeat
  throwIf(!db_, db_, "closeOrphanSessions");
  // Sessions left open by a previous crash: credit their heartbeated seconds
  // to the game's total, then close them at the last heartbeat.
  Stmt credit(db_,
              "UPDATE games SET total_seconds = total_seconds + "
              "(SELECT COALESCE(SUM(s.seconds),0) FROM sessions s"
              " WHERE s.game_id = games.id AND s.ended_at = 0 AND s.seconds > 0),"
              " last_played = MAX(last_played,"
              " (SELECT COALESCE(MAX(s.started_at + s.seconds),0) FROM sessions s"
              "  WHERE s.game_id = games.id AND s.ended_at = 0 AND s.seconds > 0))");
  throwIf(sqlite3_step(credit.st) != SQLITE_DONE, db_, "credit orphan playtime");
  Stmt s(db_, "UPDATE sessions SET ended_at = started_at + seconds WHERE ended_at = 0 AND seconds > 0");
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "close orphans");
  Stmt t(db_, "DELETE FROM sessions WHERE ended_at = 0 AND seconds = 0");
  throwIf(sqlite3_step(t.st) != SQLITE_DONE, db_, "purge empty orphans");
}

std::vector<Session> Database::sessionsForGame(int64_t gameId, int limit) const {
  throwIf(!db_, db_, "sessionsForGame");
  Stmt s(db_, "SELECT id,game_id,started_at,ended_at,seconds FROM sessions"
              " WHERE game_id = ? ORDER BY started_at DESC LIMIT ?");
  sqlite3_bind_int64(s.st, 1, gameId);
  sqlite3_bind_int(s.st, 2, limit);
  std::vector<Session> out;
  while (sqlite3_step(s.st) == SQLITE_ROW) {
    Session se;
    se.id = sqlite3_column_int64(s.st, 0);
    se.gameId = sqlite3_column_int64(s.st, 1);
    se.startedAt = sqlite3_column_int64(s.st, 2);
    se.endedAt = sqlite3_column_int64(s.st, 3);
    se.seconds = sqlite3_column_int64(s.st, 4);
    out.push_back(se);
  }
  return out;
}

std::vector<Session> Database::recentSessions(int limit) const {
  throwIf(!db_, db_, "recentSessions");
  Stmt s(db_, "SELECT id,game_id,started_at,ended_at,seconds FROM sessions"
              " WHERE ended_at > 0 ORDER BY ended_at DESC LIMIT ?");
  sqlite3_bind_int(s.st, 1, limit);
  std::vector<Session> out;
  while (sqlite3_step(s.st) == SQLITE_ROW) {
    Session se;
    se.id = sqlite3_column_int64(s.st, 0);
    se.gameId = sqlite3_column_int64(s.st, 1);
    se.startedAt = sqlite3_column_int64(s.st, 2);
    se.endedAt = sqlite3_column_int64(s.st, 3);
    se.seconds = sqlite3_column_int64(s.st, 4);
    out.push_back(se);
  }
  return out;
}

int64_t Database::totalSecondsSince(int64_t sinceEpoch) const {
  throwIf(!db_, db_, "totalSecondsSince");
  Stmt s(db_, "SELECT COALESCE(SUM(seconds),0) FROM sessions WHERE ended_at >= ?");
  sqlite3_bind_int64(s.st, 1, sinceEpoch);
  if (sqlite3_step(s.st) != SQLITE_ROW) return 0;
  return sqlite3_column_int64(s.st, 0);
}

// ------------------------------------------------------------- sync state

std::vector<SyncEntry> Database::syncEntries(int64_t gameId) const {
  throwIf(!db_, db_, "syncEntries");
  Stmt s(db_, "SELECT rel_path,local_mtime,remote_mtime,size FROM sync_state WHERE game_id = ?");
  sqlite3_bind_int64(s.st, 1, gameId);
  std::vector<SyncEntry> out;
  while (sqlite3_step(s.st) == SQLITE_ROW) {
    SyncEntry e;
    e.relPath = colText(s.st, 0);
    e.localMtime = sqlite3_column_int64(s.st, 1);
    e.remoteMtime = sqlite3_column_int64(s.st, 2);
    e.size = sqlite3_column_int64(s.st, 3);
    out.push_back(e);
  }
  return out;
}

void Database::putSyncEntry(int64_t gameId, const SyncEntry &e) {
  throwIf(!db_, db_, "putSyncEntry");
  Stmt s(db_, "INSERT INTO sync_state(game_id,rel_path,local_mtime,remote_mtime,size)"
              " VALUES(?,?,?,?,?) ON CONFLICT(game_id,rel_path)"
              " DO UPDATE SET local_mtime=excluded.local_mtime,"
              " remote_mtime=excluded.remote_mtime, size=excluded.size");
  sqlite3_bind_int64(s.st, 1, gameId);
  sqlite3_bind_text(s.st, 2, e.relPath.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_int64(s.st, 3, e.localMtime);
  sqlite3_bind_int64(s.st, 4, e.remoteMtime);
  sqlite3_bind_int64(s.st, 5, e.size);
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "upsert sync_state");
}

void Database::removeSyncEntries(int64_t gameId) {
  throwIf(!db_, db_, "removeSyncEntries");
  Stmt s(db_, "DELETE FROM sync_state WHERE game_id = ?");
  sqlite3_bind_int64(s.st, 1, gameId);
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "clear sync_state");
}

void Database::markPlaying(int64_t gameId) {
  throwIf(!db_, db_, "markPlaying");
  Stmt s(db_, "UPDATE games SET status = 1 WHERE id = ? AND status = 0");
  sqlite3_bind_int64(s.st, 1, gameId);
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "mark playing");
}

void Database::resetCoverPaths() {
  throwIf(!db_, db_, "resetCoverPaths");
  Stmt s(db_, "UPDATE games SET cover_path = '' WHERE cover_path != ''");
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "reset cover paths");
}

// --------------------------------------------------------------- settings

std::string Database::setting(const std::string &key, const std::string &def) const {
  throwIf(!db_, db_, "setting");
  Stmt s(db_, "SELECT value FROM settings WHERE key = ?");
  sqlite3_bind_text(s.st, 1, key.c_str(), -1, SQLITE_TRANSIENT);
  if (sqlite3_step(s.st) != SQLITE_ROW) return def;
  return colText(s.st, 0);
}

void Database::setSetting(const std::string &key, const std::string &value) {
  throwIf(!db_, db_, "setSetting");
  Stmt s(db_, "INSERT INTO settings(key,value) VALUES(?,?)"
              " ON CONFLICT(key) DO UPDATE SET value = excluded.value");
  sqlite3_bind_text(s.st, 1, key.c_str(), -1, SQLITE_TRANSIENT);
  sqlite3_bind_text(s.st, 2, value.c_str(), -1, SQLITE_TRANSIENT);
  throwIf(sqlite3_step(s.st) != SQLITE_DONE, db_, "set setting");
}

bool Database::settingBool(const std::string &key, bool def) const {
  return setting(key, def ? "1" : "0") != "0";
}

void Database::setSettingBool(const std::string &key, bool v) { setSetting(key, v ? "1" : "0"); }

} // namespace kr2lib
