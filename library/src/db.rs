// SPDX-License-Identifier: AGPL-3.0-only
//! 游戏库的 SQLite 数据库。
//!
//! 表结构与 C++ 版（`library/cpp/Database.cpp`）完全相同，两个实现可以交替打开
//! 同一个 `library.db`：从 C++ 版换到 Rust 版不需要迁移数据，换回去也一样。
//! SQL 语句都照搬 C++ 版，只有 `list_games` 的参数绑定有意做了修正（那里的注释
//! 写了原因）。文件末尾的测试会把这里的建表语句与 C++ 源码逐字比对。
//!
//! 用法：[`init_shared`] 打开进程共用的库，之后用 [`lock_shared`] 拿到加锁的句柄
//! 调用各个方法。所有方法都只借用 `&self`，自己不加锁，因此拿到的锁只能用在一个
//! 同步代码块里，调用结束就释放；拿着锁再去调别的会加锁的函数会死锁。
//!
//! SQLite database of the game library.
//!
//! The schema is identical to the C++ version (`library/cpp/Database.cpp`), so
//! both implementations can open the same `library.db` in turn: switching from
//! the C++ build to the Rust one needs no data migration, and neither does
//! going back. The SQL statements are taken from the C++ version; only the
//! parameter binding of `list_games` was deliberately corrected (its comment
//! explains why). The tests at the end of this file compare the table
//! definitions here with the C++ source, character by character.
//!
//! Usage: open the process-wide database with [`init_shared`], then take the
//! locked handle with [`lock_shared`] and call the methods on it. Every method
//! only borrows `&self` and never locks by itself, so a handle must be used
//! within one synchronous block and dropped afterwards; calling another locking
//! function while holding it deadlocks.

use std::fmt;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, ToSql, params, params_from_iter};

use crate::model::{Game, Session, SortKey, SyncEntry};

// 建表语句必须与 C++ 版 Database.cpp 的 kSchema 逐字相同，包括缩进和空行：
// 测试 schema_is_identical_to_the_cpp_one 会把两段原文抽出来比较。
// Keep this byte for byte identical to `kSchema` in the C++ Database.cpp,
// indentation and blank lines included: the test
// schema_is_identical_to_the_cpp_one extracts both texts and compares them.
const SCHEMA: &str = r"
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
  ";

// 所有查询 games 表的 SELECT 共用的列清单，顺序就是 read_game 读取的顺序。
// Column list shared by every SELECT over the games table, in the order
// read_game reads them.
// 注意：普通字符串用反斜杠续行时，Rust 会把换行连同下一行开头的空白一起删掉。
// 所以 SQL 里两个词之间的空白必须放在续行符之前，否则 "sessions" 和 "WHERE" 会
// 粘成一个词（见下面几条 UPDATE / SELECT）。
//
// Note: when an ordinary string continues with a backslash, Rust drops the
// newline together with the whitespace at the start of the next line. In SQL
// the whitespace between two words must therefore come before the backslash,
// or "sessions" and "WHERE" end up glued together (see the UPDATE / SELECT
// statements below).
const GAME_COLUMNS: &str = "id,path,name,original_name,vndb_id,cover_path,description,rating,votecount,\
     developer,released,length_minutes,tags_json,status,added_at,last_played,\
     total_seconds,win_w,win_h,fullscreen,save_patterns,cover_url,engine";

/// 带上下文的数据库错误，显示为 `<在做什么>: <SQLite 的报错>`。
/// A database error with context, shown as `<what was being done>: <SQLite error>`.
#[derive(Debug)]
pub struct Error {
    context: String,
    source: rusqlite::Error,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.context, self.source)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// 本模块的返回类型，错误一律是 [`Error`]。
/// Result type of this module; the error is always [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// 给 rusqlite 的结果补上"在做什么"，相当于 C++ 版的 `throwIf(…, "listGames")`。
/// Adds "what was being done" to a rusqlite result; the counterpart of
/// `throwIf(…, "listGames")` in the C++ version.
trait Context<T> {
    fn ctx(self, what: &str) -> Result<T>;
}

impl<T> Context<T> for rusqlite::Result<T> {
    fn ctx(self, what: &str) -> Result<T> {
        self.map_err(|source| Error {
            context: what.to_owned(),
            source,
        })
    }
}

/// 一条已打开的数据库连接。线程不安全，跨线程共享见 [`lock_shared`]。
/// One open database connection. Not thread-safe; for sharing between threads
/// see [`lock_shared`].
pub struct Database {
    // 连接以 NO_MUTEX 方式打开（rusqlite 的默认值）：SQLite 内部不再加锁，
    // 互斥完全交给外面的 Mutex，避免两层锁带来不必要的开销。
    // The connection is opened with NO_MUTEX (rusqlite's default): SQLite does
    // no locking of its own, mutual exclusion is left entirely to the Mutex
    // outside, which avoids paying for two layers of locks.
    conn: Connection,
}

// 进程共用的数据库连接，由 init_shared 放入。
// The process-wide database connection, installed by init_shared.
static SHARED: OnceLock<Mutex<Database>> = OnceLock::new();

/// 打开进程共用的数据库（见 [`Database::open`]）。重复调用时第一次的结果生效，
/// 后面的调用什么都不做，与 C++ 版 `Database::open` 的 `if (db_) return` 一致。
///
/// 打开或升级失败时返回错误，共用句柄保持未初始化。
///
/// Opens the process-wide database (see [`Database::open`]). When called more
/// than once the first call wins and later ones do nothing, matching the
/// `if (db_) return` of `Database::open` in the C++ version.
///
/// Returns an error when opening or upgrading fails; the shared handle then
/// stays uninitialized.
pub fn init_shared(path: impl AsRef<Path>) -> Result<()> {
    let db = Database::open(path)?;
    // set 在已经初始化时返回 Err，这里按"第一次生效"处理而不是报错。
    // `set` fails when already initialized; treat that as "first call wins"
    // instead of an error.
    let _ = SHARED.set(Mutex::new(db));
    Ok(())
}

/// 取得进程共用的数据库（已加锁）。[`init_shared`] 之前调用得到 `None`。
///
/// 拿到的句柄用完就让它离开作用域，不要跨 `.await` 保存：别的线程（包括界面线程）
/// 正等着这把锁。
///
/// Takes the process-wide database, locked. `None` before [`init_shared`].
///
/// Let the handle go out of scope as soon as done and never keep it across an
/// `.await`: other threads, the UI thread included, are waiting for the lock.
pub fn lock_shared() -> Option<MutexGuard<'static, Database>> {
    SHARED.get().map(|m| {
        // 某个线程拿着锁时 panic 会"毒化"互斥量；数据库本身仍然可用，所以直接
        // 取出继续用，而不是让之后的所有调用都报错。
        // A thread that panics while holding the lock poisons the mutex; the
        // database itself is still fine, so keep using it instead of failing
        // every later call.
        m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    })
}

/// 用进程共用的数据库做一件很短的事。只在这个调用期间持有锁：后台任务（同步、
/// 封面下载）不要把句柄留着等网络，否则界面线程一碰数据库就会被卡住。
/// [`init_shared`] 之前调用得到 `None`。
///
/// Does one short thing with the process-wide database. The lock is held only
/// for this call: background work (syncing, cover downloads) must not keep
/// the handle while waiting on the network, or the UI thread stalls the next
/// time it touches the database. `None` before [`init_shared`].
pub fn with_shared<T>(action: impl FnOnce(&Database) -> T) -> Option<T> {
    let database = lock_shared()?;
    Some(action(&database))
}

impl Database {
    /// 打开（必要时创建）数据库并把表结构升级到当前版本。
    ///
    /// 父目录必须已经存在，这里不负责创建，与 C++ 版一致（目录由 `paths` 模块建好）。
    ///
    /// Opens (creating it if needed) the database and upgrades its schema to
    /// the current version.
    ///
    /// The parent directory must already exist, same as the C++ version (the
    /// `paths` module creates it).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ctx("sqlite3_open")?;
        Self::init(conn)
    }

    /// 打开一个只存在于内存里的库，供测试使用。
    /// Opens an in-memory database, for tests.
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().ctx("sqlite3_open")?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        // 另一个进程（例如同时开着的 C++ 版）占用数据库时最多等 5 秒再报错。
        // Wait up to 5 seconds before failing while another process (say the
        // C++ build running at the same time) holds the database.
        conn.busy_timeout(Duration::from_millis(5000))
            .ctx("busy timeout")?;
        conn.execute_batch(SCHEMA).ctx("schema")?;
        // 给 cover_url / engine 两列出现之前建的旧库补列。C++ 版是直接执行
        // ALTER TABLE 并忽略"列已存在"的报错；这里先查再改，错误不会被吞掉。
        // Add the columns to databases created before cover_url / engine
        // existed. The C++ version runs ALTER TABLE and ignores the "duplicate
        // column" error; here the column is checked first, so real errors are
        // not swallowed.
        ensure_column(&conn, "games", "cover_url", "TEXT NOT NULL DEFAULT ''")?;
        ensure_column(&conn, "games", "engine", "INTEGER NOT NULL DEFAULT -1")?;
        Ok(Self { conn })
    }

    // ---------------------------------------------------------------- games

    /// 按条件列出游戏。
    ///
    /// `query` 非空时匹配名称、原始名称和 VNDB 编号（SQL `LIKE`，只对 ASCII 不区分
    /// 大小写）；`status_filter` 为 `Some` 时只返回处于该状态的游戏；`sort` 决定排序。
    ///
    /// 与 C++ 版的一处有意差别：C++ 版在"搜索词为空、只按状态筛选"时把值绑到了错误
    /// 的参数序号上（SQL 里写的是 `?2`，值却绑在 1），结果恒为空列表。这里按占位符
    /// 实际出现的顺序绑定，状态筛选能正常工作。
    ///
    /// Lists games.
    ///
    /// A non-empty `query` matches the name, the original name and the VNDB id
    /// (SQL `LIKE`, case-insensitive for ASCII only); `status_filter = Some(s)`
    /// keeps only games with status `s`; `sort` picks the order.
    ///
    /// One deliberate difference from the C++ version: with an empty query and
    /// a status filter it bound the value to the wrong parameter index (the SQL
    /// said `?2`, the value went to index 1), which always yielded an empty
    /// list. Here the values are bound in the order the placeholders appear,
    /// so the status filter works.
    pub fn list_games(
        &self,
        query: &str,
        status_filter: Option<i32>,
        sort: SortKey,
    ) -> Result<Vec<Game>> {
        let order_by = match sort {
            SortKey::Recent => "last_played DESC, added_at DESC",
            SortKey::Added => "added_at DESC",
            SortKey::Name => "name COLLATE NOCASE ASC",
            SortKey::Rating => "rating DESC, votecount DESC",
            SortKey::Time => "total_seconds DESC",
        };

        // WHERE 子句和绑定值同步追加，保证第 n 个 `?` 对应第 n 个值。
        // WHERE clauses and bound values are appended together, so the n-th
        // `?` always matches the n-th value.
        let mut clauses: Vec<&str> = Vec::new();
        let mut values: Vec<Box<dyn ToSql>> = Vec::new();
        if !query.is_empty() {
            clauses.push("(name LIKE ? OR original_name LIKE ? OR vndb_id LIKE ?)");
            let like = format!("%{query}%");
            for _ in 0..3 {
                values.push(Box::new(like.clone()));
            }
        }
        if let Some(status) = status_filter {
            clauses.push("status = ?");
            values.push(Box::new(status));
        }

        let mut sql = format!("SELECT {GAME_COLUMNS} FROM games");
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY ");
        sql.push_str(order_by);

        let mut stmt = self.conn.prepare(&sql).ctx("prepare list games")?;
        let rows = stmt
            .query_map(
                params_from_iter(values.iter().map(|v| v.as_ref())),
                read_game,
            )
            .ctx("query games")?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.ctx("read game")?);
        }
        Ok(out)
    }

    /// 按 id 取游戏，不存在时返回 `None`。
    /// Returns the game with that id, or `None`.
    pub fn game_by_id(&self, id: i64) -> Result<Option<Game>> {
        self.conn
            .query_row(
                &format!("SELECT {GAME_COLUMNS} FROM games WHERE id = ?1"),
                params![id],
                read_game,
            )
            .optional()
            .ctx("game by id")
    }

    /// 按路径取游戏，不存在时返回 `None`。
    /// Returns the game with that path, or `None`.
    pub fn game_by_path(&self, path: &str) -> Result<Option<Game>> {
        self.conn
            .query_row(
                &format!("SELECT {GAME_COLUMNS} FROM games WHERE path = ?1"),
                params![path],
                read_game,
            )
            .optional()
            .ctx("game by path")
    }

    /// 插入一个游戏并返回新的 id。
    ///
    /// `last_played`、`total_seconds`、窗口宽高和全屏标记一律写入 0，传入的 `Game` 里
    /// 这几个字段的值不起作用，这与 C++ 版的 INSERT 语句一致。宽高为 0 的含义是
    /// "启动时使用设置里的默认窗口尺寸"。
    ///
    /// Inserts a game and returns its new id.
    ///
    /// `last_played`, `total_seconds`, the window size and the fullscreen flag
    /// are always written as 0; the values in the `Game` passed in do not
    /// matter. This matches the INSERT statement of the C++ version. A size of
    /// 0 means "use the default window size from the settings at launch".
    pub fn add_game(&self, game: &Game) -> Result<i64> {
        self.conn
            .execute(
                "INSERT INTO games(path,name,original_name,vndb_id,cover_path,description,rating,\
                 votecount,developer,released,length_minutes,tags_json,status,added_at,last_played,\
                 total_seconds,win_w,win_h,fullscreen,save_patterns,cover_url,engine)\
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,0,0,0,0,0,?,?,?)",
                params![
                    game.path,
                    game.name,
                    game.original_name,
                    game.vndb_id,
                    game.cover_path,
                    game.description,
                    game.rating,
                    game.votecount,
                    game.developer,
                    game.released,
                    game.length_minutes,
                    game.tags_json,
                    game.status,
                    game.added_at,
                    game.save_patterns,
                    game.cover_url,
                    game.engine,
                ],
            )
            .ctx("insert game")?;
        Ok(self.conn.last_insert_rowid())
    }

    /// 把 `game` 的全部字段写回数据库（`added_at` 除外，它只在入库时写一次）。
    /// Writes every field of `game` back to the database, except `added_at`,
    /// which is written once when the game is added.
    pub fn update_game(&self, game: &Game) -> Result<()> {
        self.conn
            .execute(
                "UPDATE games SET path=?,name=?,original_name=?,vndb_id=?,cover_path=?,description=?,\
                 rating=?,votecount=?,developer=?,released=?,length_minutes=?,tags_json=?,status=?,\
                 last_played=?,total_seconds=?,win_w=?,win_h=?,fullscreen=?,save_patterns=?,cover_url=?,\
                 engine=? WHERE id=?",
                params![
                    game.path,
                    game.name,
                    game.original_name,
                    game.vndb_id,
                    game.cover_path,
                    game.description,
                    game.rating,
                    game.votecount,
                    game.developer,
                    game.released,
                    game.length_minutes,
                    game.tags_json,
                    game.status,
                    game.last_played,
                    game.total_seconds,
                    game.win_w,
                    game.win_h,
                    game.fullscreen,
                    game.save_patterns,
                    game.cover_url,
                    game.engine,
                    game.id,
                ],
            )
            .ctx("update game")?;
        Ok(())
    }

    /// 把游戏连同它的游玩记录和同步状态一起删除（不碰磁盘上的游戏文件）。
    /// Deletes a game together with its sessions and sync state; the game
    /// files on disk are not touched.
    pub fn remove_game(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM sessions WHERE game_id = ?1", params![id])
            .ctx("delete sessions")?;
        self.conn
            .execute("DELETE FROM sync_state WHERE game_id = ?1", params![id])
            .ctx("delete sync_state")?;
        self.conn
            .execute("DELETE FROM games WHERE id = ?1", params![id])
            .ctx("delete game")?;
        Ok(())
    }

    /// 给游戏加上一段游玩时长，并记下结束时间；状态为"未开始"时同时改为"在玩"。
    /// Adds playtime to a game and records when it finished; a game that was
    /// "not started" becomes "playing" at the same time.
    pub fn add_playtime(&self, game_id: i64, seconds: i64, finished_at: i64) -> Result<()> {
        self.conn
            .execute(
                "UPDATE games SET total_seconds = total_seconds + ?1, last_played = ?2,\
                 status = CASE WHEN status = 0 THEN 1 ELSE status END WHERE id = ?3",
                params![seconds, finished_at, game_id],
            )
            .ctx("add playtime")?;
        Ok(())
    }

    /// 启动游戏时立即把"未开始"改成"在玩"，这样"在玩"筛选在游戏运行期间就能看到它。
    /// Marks a game "playing" right at launch so that the "playing" filter
    /// already lists it while the game runs.
    pub fn mark_playing(&self, game_id: i64) -> Result<()> {
        self.conn
            .execute(
                "UPDATE games SET status = 1 WHERE id = ?1 AND status = 0",
                params![game_id],
            )
            .ctx("mark playing")?;
        Ok(())
    }

    /// 清空所有游戏的本地封面路径（用户清除了封面缓存之后调用）。
    /// Forgets the local cover path of every game; called after the user
    /// cleared the cover cache.
    pub fn reset_cover_paths(&self) -> Result<()> {
        self.conn
            .execute(
                "UPDATE games SET cover_path = '' WHERE cover_path != ''",
                [],
            )
            .ctx("reset cover paths")?;
        Ok(())
    }

    // ------------------------------------------------------------- sessions

    /// 为一次游玩新建记录并返回它的 id。
    /// Creates the row for one play session and returns its id.
    pub fn start_session(&self, game_id: i64, started_at: i64) -> Result<i64> {
        self.conn
            .execute(
                "INSERT INTO sessions(game_id, started_at, ended_at, seconds) VALUES(?1,?2,0,0)",
                params![game_id, started_at],
            )
            .ctx("insert session")?;
        Ok(self.conn.last_insert_rowid())
    }

    /// 更新一局记录：游戏运行期间心跳用它刷新已玩秒数，此时 `ended_at` 传 0。
    /// Updates a session row. The heartbeat uses it to refresh the seconds
    /// played while the game runs, passing 0 as `ended_at`.
    pub fn update_session(&self, id: i64, seconds: i64, ended_at: i64) -> Result<()> {
        self.conn
            .execute(
                "UPDATE sessions SET seconds = ?1, ended_at = ?2 WHERE id = ?3",
                params![seconds, ended_at, id],
            )
            .ctx("update session")?;
        Ok(())
    }

    /// 结束一局记录：写入最终时长和结束时间。
    /// Closes a session with its final length and end time.
    pub fn end_session(&self, id: i64, seconds: i64, ended_at: i64) -> Result<()> {
        self.update_session(id, seconds, ended_at)
    }

    /// 处理上一次异常退出留下的未结束记录。
    ///
    /// 心跳已经记下的秒数计入游戏总时长，记录在最后一次心跳处关闭；一秒都没来得及
    /// 记下的记录直接删掉。
    ///
    /// Tidies up sessions that were left open by an earlier crash.
    ///
    /// The seconds already recorded by heartbeats are credited to the game's
    /// total and the row is closed at its last heartbeat; rows without any
    /// recorded second are deleted.
    pub fn close_orphan_sessions(&self) -> Result<()> {
        self.conn
            .execute(
                "UPDATE games SET total_seconds = total_seconds + \
                 (SELECT COALESCE(SUM(s.seconds),0) FROM sessions s \
                 WHERE s.game_id = games.id AND s.ended_at = 0 AND s.seconds > 0),\
                 last_played = MAX(last_played,\
                 (SELECT COALESCE(MAX(s.started_at + s.seconds),0) FROM sessions s \
                 WHERE s.game_id = games.id AND s.ended_at = 0 AND s.seconds > 0))",
                [],
            )
            .ctx("credit orphan playtime")?;
        self.conn
            .execute(
                "UPDATE sessions SET ended_at = started_at + seconds WHERE ended_at = 0 AND seconds > 0",
                [],
            )
            .ctx("close orphans")?;
        self.conn
            .execute(
                "DELETE FROM sessions WHERE ended_at = 0 AND seconds = 0",
                [],
            )
            .ctx("purge empty orphans")?;
        Ok(())
    }

    /// 某个游戏最近的游玩记录，新的在前。
    /// Recent sessions of one game, newest first.
    pub fn sessions_for_game(&self, game_id: i64, limit: i32) -> Result<Vec<Session>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id,game_id,started_at,ended_at,seconds FROM sessions \
                 WHERE game_id = ?1 ORDER BY started_at DESC LIMIT ?2",
            )
            .ctx("prepare sessions for game")?;
        collect(&mut stmt, params![game_id, limit], read_session).ctx("query sessions for game")
    }

    /// 所有游戏最近的已结束记录，按结束时间倒序。
    /// Recently finished sessions across all games, newest end first.
    pub fn recent_sessions(&self, limit: i32) -> Result<Vec<Session>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id,game_id,started_at,ended_at,seconds FROM sessions \
                 WHERE ended_at > 0 ORDER BY ended_at DESC LIMIT ?1",
            )
            .ctx("prepare recent sessions")?;
        collect(&mut stmt, params![limit], read_session).ctx("query recent sessions")
    }

    /// 某个时间点之后结束的各局时长之和（统计页的"本周""本月"）。
    /// Sum of the lengths of the sessions finished since `since` (the "this
    /// week" / "this month" figures of the stats page).
    pub fn total_seconds_since(&self, since: i64) -> Result<i64> {
        self.conn
            .query_row(
                "SELECT COALESCE(SUM(seconds),0) FROM sessions WHERE ended_at >= ?1",
                params![since],
                |row| row.get::<_, i64>(0),
            )
            .ctx("total seconds since")
    }

    // ------------------------------------------------------------ sync state

    /// 某个游戏的全部同步条目。
    /// All sync records of one game.
    pub fn sync_entries(&self, game_id: i64) -> Result<Vec<SyncEntry>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT rel_path,local_mtime,remote_mtime,size FROM sync_state WHERE game_id = ?1",
            )
            .ctx("prepare sync entries")?;
        collect(&mut stmt, params![game_id], read_sync_entry).ctx("query sync entries")
    }

    /// 写入（或替换）一条同步条目。
    /// Inserts or replaces one sync record.
    pub fn put_sync_entry(&self, game_id: i64, entry: &SyncEntry) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO sync_state(game_id,rel_path,local_mtime,remote_mtime,size)\
                 VALUES(?1,?2,?3,?4,?5) ON CONFLICT(game_id,rel_path)\
                 DO UPDATE SET local_mtime=excluded.local_mtime,\
                 remote_mtime=excluded.remote_mtime, size=excluded.size",
                params![
                    game_id,
                    entry.rel_path,
                    entry.local_mtime,
                    entry.remote_mtime,
                    entry.size
                ],
            )
            .ctx("upsert sync_state")?;
        Ok(())
    }

    /// 删除某个游戏的全部同步条目。
    /// Deletes every sync record of one game.
    pub fn remove_sync_entries(&self, game_id: i64) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM sync_state WHERE game_id = ?1",
                params![game_id],
            )
            .ctx("clear sync_state")?;
        Ok(())
    }

    // --------------------------------------------------------------- settings

    /// 读取一个设置；键不存在时返回 `default`。
    /// Reads one setting, returning `default` when the key does not exist.
    pub fn setting(&self, key: &str, default: &str) -> Result<String> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ctx("get setting")
            .map(|value| value.unwrap_or_else(|| default.to_owned()))
    }

    /// 写入一个设置，键已存在时覆盖。
    /// Writes one setting, overwriting an existing value.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2)\
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .ctx("set setting")?;
        Ok(())
    }

    /// 布尔设置：存的值不是 `"0"` 就算开启。键不存在时返回 `default`。
    /// Boolean setting: any stored value other than `"0"` counts as on.
    /// Returns `default` when the key does not exist.
    pub fn setting_bool(&self, key: &str, default: bool) -> Result<bool> {
        Ok(self.setting(key, if default { "1" } else { "0" })? != "0")
    }

    /// 写入布尔设置，存成 `"1"` 或 `"0"`。
    /// Writes a boolean setting as `"1"` or `"0"`.
    pub fn set_setting_bool(&self, key: &str, value: bool) -> Result<()> {
        self.set_setting(key, if value { "1" } else { "0" })
    }
}

/// 如果 `table` 还没有 `column` 这一列，就按 `declaration` 补上。
/// Adds `column` to `table` with `declaration` unless it already exists.
fn ensure_column(conn: &Connection, table: &str, column: &str, declaration: &str) -> Result<()> {
    // 表名和列名都来自本文件里的常量，不是用户输入，所以直接拼进 SQL。
    // Table and column names are constants of this file, not user input, so
    // they are interpolated into the SQL directly.
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .ctx("prepare table_info")?;
    let mut rows = stmt.query([]).ctx("table_info")?;
    while let Some(row) = rows.next().ctx("read table_info")? {
        let name: String = row.get(1).ctx("read table_info name")?;
        if name == column {
            return Ok(());
        }
    }
    conn.execute_batch(&format!(
        "ALTER TABLE {table} ADD COLUMN {column} {declaration}"
    ))
    .ctx("add column")?;
    Ok(())
}

// 下面的 read_* 函数把一行转换成结构体。C++ 版经 sqlite3_column_* 读取，NULL 会得到
// 0 或空串；这里保持同样的容错：任何 NULL 列都退回该类型的零值，旧库或手工改过的
// 行因此不会让整个列表读不出来。
// The read_* functions below turn a row into a struct. The C++ version reads
// through sqlite3_column_*, where NULL comes back as 0 or an empty string. The
// same tolerance is kept here: a NULL column falls back to the zero value of
// its type, so an old or hand-edited row cannot make a whole list unreadable.

fn text(row: &Row<'_>, index: usize) -> rusqlite::Result<String> {
    Ok(row.get::<_, Option<String>>(index)?.unwrap_or_default())
}

fn integer(row: &Row<'_>, index: usize) -> rusqlite::Result<i32> {
    Ok(row.get::<_, Option<i32>>(index)?.unwrap_or(0))
}

fn bigint(row: &Row<'_>, index: usize) -> rusqlite::Result<i64> {
    Ok(row.get::<_, Option<i64>>(index)?.unwrap_or(0))
}

fn real(row: &Row<'_>, index: usize) -> rusqlite::Result<f64> {
    Ok(row.get::<_, Option<f64>>(index)?.unwrap_or(0.0))
}

/// 列顺序见 [`GAME_COLUMNS`]。Column order: see [`GAME_COLUMNS`].
fn read_game(row: &Row<'_>) -> rusqlite::Result<Game> {
    Ok(Game {
        id: bigint(row, 0)?,
        path: text(row, 1)?,
        name: text(row, 2)?,
        original_name: text(row, 3)?,
        vndb_id: text(row, 4)?,
        cover_path: text(row, 5)?,
        description: text(row, 6)?,
        rating: real(row, 7)?,
        votecount: integer(row, 8)?,
        developer: text(row, 9)?,
        released: text(row, 10)?,
        length_minutes: integer(row, 11)?,
        tags_json: text(row, 12)?,
        status: integer(row, 13)?,
        added_at: bigint(row, 14)?,
        last_played: bigint(row, 15)?,
        total_seconds: bigint(row, 16)?,
        win_w: integer(row, 17)?,
        win_h: integer(row, 18)?,
        fullscreen: integer(row, 19)?,
        save_patterns: text(row, 20)?,
        cover_url: text(row, 21)?,
        engine: integer(row, 22)?,
    })
}

/// 列顺序：id, game_id, started_at, ended_at, seconds。
/// Column order: id, game_id, started_at, ended_at, seconds.
fn read_session(row: &Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        id: bigint(row, 0)?,
        game_id: bigint(row, 1)?,
        started_at: bigint(row, 2)?,
        ended_at: bigint(row, 3)?,
        seconds: bigint(row, 4)?,
    })
}

/// 列顺序：rel_path, local_mtime, remote_mtime, size。
/// Column order: rel_path, local_mtime, remote_mtime, size.
fn read_sync_entry(row: &Row<'_>) -> rusqlite::Result<SyncEntry> {
    Ok(SyncEntry {
        rel_path: text(row, 0)?,
        local_mtime: bigint(row, 1)?,
        remote_mtime: bigint(row, 2)?,
        size: bigint(row, 3)?,
    })
}

/// 执行已经 prepare 好的语句，把每一行用 `read` 转换成 `T` 收集起来。
/// Runs a prepared statement and collects every row, converted by `read`.
fn collect<T, P: rusqlite::Params>(
    stmt: &mut rusqlite::Statement<'_>,
    params: P,
    read: fn(&Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Vec<T>> {
    let rows = stmt.query_map(params, read)?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一个用于测试的游戏，只有名称和路径各不相同。
    /// Builds a game for tests; only name and path differ between them.
    fn sample(name: &str) -> Game {
        Game {
            path: format!("/games/{name}"),
            name: name.to_owned(),
            original_name: format!("{name}.orig"),
            ..Game::default()
        }
    }

    fn names(games: &[Game]) -> Vec<&str> {
        games.iter().map(|g| g.name.as_str()).collect()
    }

    #[test]
    fn schema_is_identical_to_the_cpp_one() {
        // 直接从 C++ 源码里抽出 kSchema 的原始字符串，与上面的 SCHEMA 比较。
        // 这样任何一边改了表结构，测试都会立刻失败，提醒两边同步修改。
        // 等将来 C++ 实现被删除时，这个测试也要一起删掉。
        //
        // Extracts the raw string of `kSchema` straight from the C++ source and
        // compares it with SCHEMA above. Whichever side changes the schema, the
        // test fails at once and asks for the other side to be updated too.
        // Remove this test together with the C++ implementation some day.
        let cpp = include_str!("../cpp/Database.cpp");
        let start = cpp.find("R\"(").expect("kSchema raw string start") + "R\"(".len();
        let end = cpp[start..].find(")\";").expect("kSchema raw string end") + start;
        let cpp_schema = cpp[start..end].trim();
        assert_eq!(SCHEMA.trim(), cpp_schema);
    }

    #[test]
    fn add_update_and_fetch_round_trip() {
        let db = Database::open_in_memory().unwrap();
        let mut game = sample("saya");
        game.description = "沙耶之歌".to_owned();
        game.rating = 8.4;
        game.votecount = 3000;
        game.released = "2003-12-26".to_owned();
        game.tags_json = r#"["Drama","Nakige"]"#.to_owned();
        game.engine = 1;
        game.cover_url = "https://example.invalid/saya.jpg".to_owned();
        game.added_at = 1_700_000_000;
        // 下面这些是"窗口和累计"字段：add_game 按设计一律写 0。
        // The fields below are window and totals: add_game deliberately
        // writes 0 for all of them.
        game.last_played = 42;
        game.total_seconds = 99;
        let id = db.add_game(&game).unwrap();
        assert_eq!(id, 1);
        game.id = id;

        let stored = db.game_by_id(id).unwrap().unwrap();
        assert_eq!(
            stored,
            Game {
                last_played: 0,
                total_seconds: 0,
                win_w: 0,
                win_h: 0,
                ..game.clone()
            }
        );

        // 改完再写回去，所有列都要跟着变。After an update every column must
        // follow.
        game.name = "沙耶之歌".to_owned();
        game.status = 2;
        game.total_seconds = 3600;
        game.last_played = 1_700_000_500;
        game.win_w = 1920;
        game.win_h = 1080;
        game.fullscreen = 1;
        game.save_patterns = "savedata*,*.sav".to_owned();
        db.update_game(&game).unwrap();
        assert_eq!(db.game_by_path(&game.path).unwrap().unwrap(), game);

        // id 不存在 / 路径不存在 → None。Unknown id or path → None.
        assert!(db.game_by_id(999).unwrap().is_none());
        assert!(db.game_by_path("/nowhere").unwrap().is_none());
    }

    #[test]
    fn sort_orders() {
        let db = Database::open_in_memory().unwrap();
        let mut a = sample("b-second");
        a.rating = 7.0;
        a.votecount = 10;
        a.added_at = 200;
        a.last_played = 100;
        a.total_seconds = 50;
        let mut b = sample("a-first");
        b.rating = 7.0;
        b.votecount = 99;
        b.added_at = 100;
        b.last_played = 300;
        b.total_seconds = 500;
        let mut c = sample("C-third");
        c.rating = 9.0;
        c.added_at = 300;
        c.last_played = 100;
        c.total_seconds = 5;
        for game in [&mut a, &mut b, &mut c] {
            game.id = db.add_game(game).unwrap();
            // last_played 和 total_seconds 不在 INSERT 的参数里（入库时一律写 0），
            // 要用 update_game 写进去。
            // last_played and total_seconds are not parameters of the INSERT
            // (both are written as 0 when a game is added), so they go in
            // through update_game.
            db.update_game(game).unwrap();
        }

        let list =
            |query: &str, status: Option<i32>, sort| db.list_games(query, status, sort).unwrap();
        // 最近游玩：last_played 相同时按入库时间倒序。
        // Recent: on equal last_played, newer added_at first.
        assert_eq!(
            names(&list("", None, SortKey::Recent)),
            ["a-first", "C-third", "b-second"]
        );
        assert_eq!(
            names(&list("", None, SortKey::Added)),
            ["C-third", "b-second", "a-first"]
        );
        // 名称排序不分大小写。Name sort ignores case.
        assert_eq!(
            names(&list("", None, SortKey::Name)),
            ["a-first", "b-second", "C-third"]
        );
        // 评分相同时投票多的在前。On equal rating more votes first.
        assert_eq!(
            names(&list("", None, SortKey::Rating)),
            ["C-third", "a-first", "b-second"]
        );
        assert_eq!(
            names(&list("", None, SortKey::Time)),
            ["a-first", "b-second", "C-third"]
        );
    }

    #[test]
    fn query_matches_name_original_name_and_vndb_id() {
        let db = Database::open_in_memory().unwrap();
        let mut game = sample("saya");
        game.name = "沙耶之歌".to_owned();
        game.original_name = "Saya no Uta".to_owned();
        game.vndb_id = "v97".to_owned();
        db.add_game(&game).unwrap();
        db.add_game(&sample("other")).unwrap();

        let find = |query: &str| -> Vec<String> {
            db.list_games(query, None, SortKey::Recent)
                .unwrap()
                .into_iter()
                .map(|game| game.name)
                .collect()
        };
        assert_eq!(find("沙耶"), ["沙耶之歌"]);
        // LIKE 只对 ASCII 不区分大小写。LIKE is case-insensitive for ASCII only.
        assert_eq!(find("SAYA NO"), ["沙耶之歌"]);
        assert_eq!(find("v97"), ["沙耶之歌"]);
        assert_eq!(find("nothing").len(), 0);
        assert_eq!(find("").len(), 2);
    }

    #[test]
    fn status_filter_works_without_a_search_term() {
        // 回归测试：C++ 版在这种情况下返回空列表（值绑到了错误的参数序号）。
        // Regression test: the C++ version returns an empty list here (the
        // value was bound to the wrong parameter index).
        let db = Database::open_in_memory().unwrap();
        let fresh = sample("fresh");
        let mut done = sample("done");
        done.status = 2;
        db.add_game(&fresh).unwrap();
        db.add_game(&done).unwrap();

        let playing = db.list_games("", Some(1), SortKey::Recent).unwrap();
        assert!(playing.is_empty());
        let finished = db.list_games("", Some(2), SortKey::Recent).unwrap();
        assert_eq!(names(&finished), ["done"]);
        // 搜索词与状态筛选同时出现时两个条件都要生效。
        // With a search term and a status filter both conditions apply.
        assert_eq!(
            names(&db.list_games("do", Some(2), SortKey::Recent).unwrap()),
            ["done"]
        );
        assert!(
            db.list_games("do", Some(0), SortKey::Recent)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn remove_game_deletes_sessions_and_sync_state() {
        let db = Database::open_in_memory().unwrap();
        let id = db.add_game(&sample("gone")).unwrap();
        let other = db.add_game(&sample("stays")).unwrap();
        let session = db.start_session(id, 10).unwrap();
        db.end_session(session, 30, 40).unwrap();
        db.put_sync_entry(
            id,
            &SyncEntry {
                rel_path: "saves.tar".into(),
                ..SyncEntry::default()
            },
        )
        .unwrap();
        db.remove_game(id).unwrap();

        assert!(db.game_by_id(id).unwrap().is_none());
        assert!(db.sessions_for_game(id, 20).unwrap().is_empty());
        assert!(db.sync_entries(id).unwrap().is_empty());
        assert!(db.game_by_id(other).unwrap().is_some());
        assert!(db.recent_sessions(50).unwrap().is_empty());
    }

    #[test]
    fn playtime_bookkeeping() {
        let db = Database::open_in_memory().unwrap();
        let id = db.add_game(&sample("timing")).unwrap();

        let session = db.start_session(id, 1_000).unwrap();
        // 启动即"在玩"；已经是别的状态时不会被改回去。
        // Launching marks the game "playing"; any other status is kept.
        db.mark_playing(id).unwrap();
        assert_eq!(db.game_by_id(id).unwrap().unwrap().status, 1);
        // 心跳只刷新秒数，记录仍未结束。
        // The heartbeat only refreshes the seconds; the row stays open.
        db.update_session(session, 10, 0).unwrap();
        let open = db.sessions_for_game(id, 20).unwrap();
        assert_eq!(
            open,
            [Session {
                id: session,
                game_id: id,
                started_at: 1_000,
                ended_at: 0,
                seconds: 10
            }]
        );

        db.end_session(session, 30, 1_030).unwrap();
        db.add_playtime(id, 30, 1_030).unwrap();
        let game = db.game_by_id(id).unwrap().unwrap();
        assert_eq!(
            (game.total_seconds, game.last_played, game.status),
            (30, 1_030, 1)
        );

        db.mark_playing(id).unwrap();
        db.add_playtime(id, 5, 2_000).unwrap();
        assert_eq!(db.game_by_id(id).unwrap().unwrap().status, 1);

        // "通关"的游戏再玩一次仍是"通关"。A finished game stays finished.
        let mut finished = db.game_by_id(id).unwrap().unwrap();
        finished.status = 2;
        db.update_game(&finished).unwrap();
        db.add_playtime(id, 1, 3_000).unwrap();
        assert_eq!(db.game_by_id(id).unwrap().unwrap().status, 2);
        assert_eq!(db.game_by_id(id).unwrap().unwrap().total_seconds, 36);

        // 统计：只算某时间点之后结束的局。Totals only count sessions that
        // ended after the given time.
        assert_eq!(db.total_seconds_since(0).unwrap(), 30);
        assert_eq!(db.total_seconds_since(1_030).unwrap(), 30);
        assert_eq!(db.total_seconds_since(1_031).unwrap(), 0);
        assert_eq!(db.recent_sessions(50).unwrap().len(), 1);
    }

    #[test]
    fn close_orphan_sessions_credits_recorded_time() {
        let db = Database::open_in_memory().unwrap();
        let heartbeat = db.add_game(&sample("heartbeat")).unwrap();
        let untouched = db.add_game(&sample("untouched")).unwrap();
        let already = db.add_game(&sample("already-closed")).unwrap();

        let row = db.start_session(heartbeat, 500).unwrap();
        db.update_session(row, 47, 0).unwrap();
        db.start_session(untouched, 600).unwrap();
        let closed = db.start_session(already, 700).unwrap();
        db.end_session(closed, 80, 780).unwrap();
        let prev_total = db.game_by_id(already).unwrap().unwrap().total_seconds;

        db.close_orphan_sessions().unwrap();

        // 记过秒数的：计入总时长，结束时间落在最后一次心跳。
        // Rows with recorded seconds: credited, closed at the last heartbeat.
        let game = db.game_by_id(heartbeat).unwrap().unwrap();
        assert_eq!((game.total_seconds, game.last_played), (47, 547));
        assert_eq!(
            db.sessions_for_game(heartbeat, 20).unwrap(),
            [Session {
                id: row,
                game_id: heartbeat,
                started_at: 500,
                ended_at: 547,
                seconds: 47
            }]
        );
        // 一秒都没记的：直接删除。Rows without seconds: deleted.
        assert!(db.sessions_for_game(untouched, 20).unwrap().is_empty());
        assert_eq!(db.game_by_id(untouched).unwrap().unwrap().total_seconds, 0);
        // 已经结束的：原样保留。Already closed rows: untouched.
        assert_eq!(
            db.game_by_id(already).unwrap().unwrap().total_seconds,
            prev_total
        );
        assert_eq!(db.recent_sessions(50).unwrap().len(), 2);

        // 再跑一次是幂等的。Running it again changes nothing.
        db.close_orphan_sessions().unwrap();
        assert_eq!(db.game_by_id(heartbeat).unwrap().unwrap().total_seconds, 47);
    }

    #[test]
    fn sync_entries_are_replaced_per_game() {
        let db = Database::open_in_memory().unwrap();
        let id = db.add_game(&sample("sync")).unwrap();
        let other = db.add_game(&sample("other")).unwrap();
        let first = SyncEntry {
            rel_path: "a.dat".into(),
            local_mtime: 1,
            remote_mtime: 2,
            size: 3,
        };
        db.put_sync_entry(id, &first).unwrap();
        // 同一个 (game, path) 再写一次是替换而不是新增。
        // Writing the same (game, path) again replaces the row.
        let replaced = SyncEntry {
            local_mtime: 10,
            ..first.clone()
        };
        db.put_sync_entry(id, &replaced).unwrap();
        db.put_sync_entry(other, &first).unwrap();
        assert_eq!(db.sync_entries(id).unwrap(), [replaced]);

        db.remove_sync_entries(id).unwrap();
        assert!(db.sync_entries(id).unwrap().is_empty());
        assert_eq!(db.sync_entries(other).unwrap(), [first]);
    }

    #[test]
    fn settings_round_trip() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.setting("missing", "fallback").unwrap(), "fallback");
        assert!(db.setting_bool("missing", true).unwrap());
        assert!(!db.setting_bool("missing", false).unwrap());

        db.set_setting("theme", "dark").unwrap();
        db.set_setting("theme", "light").unwrap();
        assert_eq!(db.setting("theme", "system").unwrap(), "light");

        db.set_setting_bool("flag", true).unwrap();
        assert!(db.setting_bool("flag", false).unwrap());
        db.set_setting_bool("flag", false).unwrap();
        assert!(!db.setting_bool("flag", true).unwrap());
        // 只有精确的 "0" 算关闭，与 C++ 版一致。
        // Only an exact "0" counts as off, as in the C++ version.
        db.set_setting("flag", "off").unwrap();
        assert!(db.setting_bool("flag", false).unwrap());
    }

    #[test]
    fn reset_cover_paths_only_touches_non_empty_paths() {
        let db = Database::open_in_memory().unwrap();
        let mut with_cover = sample("covered");
        with_cover.cover_path = "/covers/abc.jpg".to_owned();
        with_cover.cover_url = "https://example.invalid/abc.jpg".to_owned();
        db.add_game(&with_cover).unwrap();
        db.add_game(&sample("bare")).unwrap();
        db.reset_cover_paths().unwrap();
        for game in db.list_games("", None, SortKey::Recent).unwrap() {
            assert!(game.cover_path.is_empty());
        }
        // 来源地址保留，封面可以按需重新下载。
        // The source URL is kept so the cover can be downloaded again.
        assert_eq!(
            db.game_by_path(&with_cover.path)
                .unwrap()
                .unwrap()
                .cover_url,
            with_cover.cover_url
        );
    }

    #[test]
    fn add_game_rejects_a_duplicate_path() {
        // 调用方靠这个错误判断"游戏已在库中"。Callers use this error to detect
        // that a game is already in the library.
        let db = Database::open_in_memory().unwrap();
        db.add_game(&sample("dupe")).unwrap();
        let err = db.add_game(&sample("dupe")).unwrap_err();
        assert_eq!(
            err.to_string(),
            "insert game: UNIQUE constraint failed: games.path"
        );
    }

    #[test]
    fn opens_a_database_created_before_cover_url_and_engine() {
        // 模拟旧库：只有早期版本的那几列。Simulates an old database that only
        // has the early columns.
        let dir = std::env::temp_dir().join(format!("kirisame-db-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("legacy.db");
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE games (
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
                  save_patterns TEXT NOT NULL DEFAULT ''
                );
                INSERT INTO games(path, name) VALUES('/old', 'Old Game');",
            )
            .unwrap();
        }

        let db = Database::open(&path).unwrap();
        let game = db.game_by_path("/old").unwrap().unwrap();
        assert_eq!(game.name, "Old Game");
        // 新列带上默认值。The new columns carry their defaults.
        assert_eq!((game.cover_url.as_str(), game.engine), ("", -1));
        // 升级后的库可以正常写入。The upgraded database accepts writes.
        let mut updated = game.clone();
        updated.engine = 1;
        updated.cover_url = "https://example.invalid/old.jpg".to_owned();
        db.update_game(&updated).unwrap();
        assert_eq!(db.game_by_path("/old").unwrap().unwrap(), updated);
        // 再打开一次（迁移再跑一遍）不出错。Opening again reruns the
        // migration without an error.
        drop(db);
        let db = Database::open(&path).unwrap();
        assert_eq!(db.game_by_path("/old").unwrap().unwrap(), updated);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
