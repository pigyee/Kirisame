// SPDX-License-Identifier: AGPL-3.0-only
//! 游玩时长的记录：每运行一次游戏记一条会话（`sessions` 表的一行），运行期间靠心跳
//! 刷新，进程退出时收尾。对应 C++ 版的 `PlaytimeTracker.cpp`。
//!
//! 计时用的是墙钟时间（现在减去开始时刻），所以库应用自己崩溃最多丢掉最后一次心跳
//! 之后的时长。先写会话记录再启动进程：游戏一启动就崩溃也会留下一条痕迹。
//!
//! 用法：由窗口持有一个 [`PlaytimeTracker`]。启动游戏用 [`PlaytimeTracker::launch`]，
//! 之后每隔 10 秒（界面上的定时器）调用一次 [`PlaytimeTracker::heartbeat`]。游戏进程
//! 退出时，创建时给出的回调被调用，回调里调用 [`PlaytimeTracker::finish`] 完成记账。
//! 应用退出时调用 [`PlaytimeTracker::shutdown`]。
//!
//! 它只能在界面线程上使用：等待进程退出的代码挂在主循环上。
//!
//! Playtime tracking: one session (one row of the `sessions` table) per run
//! of a game, refreshed by a heartbeat while it runs and finalized when the
//! process exits; the counterpart of `PlaytimeTracker.cpp` in the C++ version.
//!
//! Wall-clock time is used (now minus the start), so a crash of the library
//! app itself loses at most the time since the last heartbeat. The session
//! row is written before the process starts: a game that crashes right away
//! still leaves a trace.
//!
//! Usage: the window owns a [`PlaytimeTracker`]. Start a game with
//! [`PlaytimeTracker::launch`] and call [`PlaytimeTracker::heartbeat`] every
//! 10 seconds (a UI timer). When the game process exits the callback given at
//! construction runs; it calls [`PlaytimeTracker::finish`] to complete the
//! bookkeeping. Call [`PlaytimeTracker::shutdown`] when the app quits.
//!
//! UI thread only: the code waiting for a process to exit lives on the main
//! loop.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use crate::db;
use crate::launcher;
use crate::model::{Game, GameEngine};
use crate::sync;

/// 启动游戏时要用到的默认值，由调用方从设置里读好传进来。
///
/// Defaults for launching a game, read from the settings by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaunchDefaults {
    /// 游戏自己没设窗口尺寸（或设成了 0）时用的宽度和高度。
    /// Width and height for a game without its own window size (or with 0).
    pub width: i32,
    pub height: i32,
    /// 游戏退出后自动上传存档：设置里打开了，而且配置了 WebDAV。
    /// Upload saves when the game exits: the setting is on and WebDAV is
    /// configured.
    pub auto_upload: bool,
}

/// 游戏没能启动的原因。Why a game could not be started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchError {
    /// 这个游戏已经在运行。The game is running already.
    AlreadyRunning,
    /// 找不到引擎的可执行文件；`ons` 为真说明要找的是 ONS 引擎而不是
    /// `kirisame`。
    ///
    /// The engine executable was not found; `ons` tells whether it is the ONS
    /// engine rather than `kirisame`.
    PlayerNotFound { ons: bool },
    /// 进程拉不起来，带着 GLib 的报错。
    /// The process could not be spawned; carries GLib's message.
    SpawnFailed(String),
}

impl LaunchError {
    /// 与 C++ 版错误字符串相同的短代码，界面按它挑选提示文字。
    ///
    /// A short code, identical to the error strings of the C++ version; the
    /// UI picks its message by it.
    pub fn code(&self) -> &str {
        match self {
            Self::AlreadyRunning => "already running",
            Self::PlayerNotFound { ons: false } => "player-not-found",
            Self::PlayerNotFound { ons: true } => "onsyuri-not-found",
            Self::SpawnFailed(_) => "spawn-failed",
        }
    }
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SpawnFailed(message) => write!(f, "{}: {message}", self.code()),
            _ => f.write_str(self.code()),
        }
    }
}

/// 一次运行中的游戏。One running game.
struct Run {
    game: Game,
    /// `sessions` 表里的行号；没记上时为 `None`（计时是尽力而为的，不该因此不让
    /// 玩游戏）。
    ///
    /// Row id in the `sessions` table; `None` when it could not be written
    /// (tracking is best effort and must not keep anyone from playing).
    session_row: Option<i64>,
    started_at: i64,
    process: gio::Subprocess,
    auto_upload: bool,
}

/// 游玩时长的记录器。见模块说明了解用法。
/// The playtime tracker; see the module docs for how to use it.
pub struct PlaytimeTracker {
    /// 运行中的游戏，按游戏编号索引。Running games, by game id.
    running: HashMap<i64, Run>,
    /// 游戏进程退出时被调用，参数是游戏编号。
    /// Called when a game process exits, with the game id.
    on_exited: Rc<dyn Fn(i64)>,
    /// 找引擎的可执行文件。测试时换成假的。
    /// Locates the engine executable; a fake one in tests.
    find_player: Rc<dyn Fn(GameEngine) -> Option<PathBuf>>,
}

impl PlaytimeTracker {
    /// 创建记录器。游戏进程退出时（在界面线程上）调用 `on_exited`，参数是游戏编号；
    /// 回调里要调用 [`PlaytimeTracker::finish`]。
    ///
    /// Creates the tracker. When a game process exits, `on_exited` is called
    /// (on the UI thread) with the game id; the callback has to call
    /// [`PlaytimeTracker::finish`].
    pub fn new(on_exited: impl Fn(i64) + 'static) -> Self {
        Self {
            running: HashMap::new(),
            on_exited: Rc::new(on_exited),
            find_player: Rc::new(|engine| match engine {
                GameEngine::Ons => launcher::find_onsyuri(),
                GameEngine::Kiri => launcher::find_player(),
            }),
        }
    }

    /// 换一种查找引擎的方式。测试时用它给出一个假的"播放器"。
    ///
    /// Replaces the way the engine is located; tests use it to provide a fake
    /// "player".
    pub fn with_player_finder(
        mut self,
        find_player: impl Fn(GameEngine) -> Option<PathBuf> + 'static,
    ) -> Self {
        self.find_player = Rc::new(find_player);
        self
    }

    /// 启动游戏并开始计时。返回时进程已经在运行；之后它退出会触发创建时给出的
    /// 回调。必须在界面线程上调用。
    ///
    /// Starts the game and begins timing. The process is running when this
    /// returns; its exit later triggers the callback given at construction.
    /// Must be called on the UI thread.
    pub fn launch(&mut self, game: &Game, defaults: &LaunchDefaults) -> Result<(), LaunchError> {
        if self.is_running(game.id) {
            return Err(LaunchError::AlreadyRunning);
        }
        // 游戏没指定引擎时按目录内容判断。
        // Without a stored engine, tell it from the folder's contents.
        let engine = game
            .engine_kind()
            .unwrap_or_else(|| launcher::detect_engine(&game.path));
        let player = (self.find_player)(engine).ok_or(LaunchError::PlayerNotFound {
            ons: engine == GameEngine::Ons,
        })?;
        // 只要有一边不是正数，宽高就都用默认值。
        // Unless both are positive, width and height both come from the
        // defaults.
        let (width, height) = if game.win_w > 0 && game.win_h > 0 {
            (game.win_w, game.win_h)
        } else {
            (defaults.width, defaults.height)
        };

        let started_at = now();
        // 先写会话记录再启动进程：进程刚起来就崩溃也留下一条痕迹。
        // The session row goes in before the process starts, so a crash right
        // after spawning still leaves a trace.
        let session_row =
            db::with_shared(|db| db.start_session(game.id, started_at)).and_then(Result::ok);
        // 立刻把状态标成"在玩"，运行期间筛选"在玩"时它就在列表里。
        // Mark it as playing right away, so that it shows up under "Playing"
        // while it runs.
        bookkeeping(|db| {
            let _ = db.mark_playing(game.id);
        });

        let process = launcher::launch(
            &player,
            engine,
            &game.path,
            width,
            height,
            game.fullscreen != 0,
        )
        .map_err(|message| {
            // 没启动成功：把刚开的会话按 0 秒关掉。
            // Not started: close the session just opened, at 0 seconds.
            if let Some(row) = session_row {
                let ended = now();
                bookkeeping(move |db| {
                    let _ = db.end_session(row, 0, ended);
                });
            }
            LaunchError::SpawnFailed(message)
        })?;

        // 等进程退出。它只能挂在主循环上，所以这个函数必须在界面线程里调用；退出的
        // 回调也因此落在界面线程上。
        //
        // Wait for the process to exit. This can only live on the main loop,
        // which is why this function has to be called on the UI thread; the
        // exit callback lands on that thread too.
        let waiter = process.clone();
        let on_exited = Rc::clone(&self.on_exited);
        let game_id = game.id;
        glib::spawn_future_local(async move {
            let _ = waiter.wait_future().await;
            on_exited(game_id);
        });

        self.running.insert(
            game.id,
            Run {
                game: game.clone(),
                session_row,
                started_at,
                process,
                auto_upload: defaults.auto_upload,
            },
        );
        Ok(())
    }

    /// 游戏进程退出之后收尾：结束会话记录、累计时长，必要时自动上传存档。返回这
    /// 一局的秒数；这个游戏不在运行中时为 `None`。
    ///
    /// 由创建时给出的回调调用，见 [`PlaytimeTracker::new`]。
    ///
    /// Wraps up after a game process exited: closes the session, adds the
    /// playtime and, if wanted, uploads the saves. Gives the seconds of this
    /// run; `None` when the game is not running.
    ///
    /// Called from the callback given at construction, see
    /// [`PlaytimeTracker::new`].
    pub fn finish(&mut self, game_id: i64) -> Option<i64> {
        let run = self.running.remove(&game_id)?;
        let ended = now();
        let seconds = (ended - run.started_at).max(0);
        close_session(&run, seconds, ended);
        // 游戏退出后自动上传存档。失败不出声：详情页的数字会刷新，失败的原因写在
        // 同步日志里。
        //
        // Upload the saves after the game exited. Failures stay quiet: the
        // numbers on the detail page refresh, and the reason is in the sync
        // log.
        if run.auto_upload {
            sync::sync_async(run.game, sync::Direction::Upload, |_| {});
        }
        Some(seconds)
    }

    /// 刷新每个运行中游戏的会话时长，由定时器每 10 秒调用一次：库应用自己崩溃时
    /// 最多丢掉这么久。
    ///
    /// Refreshes the session length of every running game; a timer calls it
    /// every 10 seconds, so a crash of the library app loses at most that
    /// much.
    pub fn heartbeat(&self) {
        for run in self.running.values() {
            // 已经退出的进程马上会被收尾，不用再更新。
            // An exited process is wrapped up in a moment; nothing to update.
            if !launcher::is_running(Some(&run.process)) {
                continue;
            }
            let seconds = now() - run.started_at;
            if seconds > 0 {
                let row = run.session_row;
                bookkeeping(move |db| {
                    if let Some(row) = row {
                        let _ = db.update_session(row, seconds, 0);
                    }
                });
            }
        }
    }

    /// 库应用退出时调用。已经退出的游戏按实际时长收尾；还在运行的游戏把记录保持
    /// 在"未结束"的状态，带着最后一次心跳的时长，下次启动时由
    /// `close_orphan_sessions` 收尾。
    ///
    /// Called when the library app quits. Games that have already exited are
    /// closed with their real length; a game still running keeps its record
    /// open with the length of the last heartbeat, and
    /// `close_orphan_sessions` tidies it on the next start.
    pub fn shutdown(&mut self) {
        for (_, run) in self.running.drain() {
            let ended = now();
            let seconds = (ended - run.started_at).max(0);
            if launcher::is_running(Some(&run.process)) {
                let row = run.session_row;
                bookkeeping(move |db| {
                    if let Some(row) = row {
                        let _ = db.update_session(row, seconds, 0);
                    }
                });
            } else {
                close_session(&run, seconds, ended);
            }
        }
    }

    /// 游戏是否正在运行。Whether the game is running.
    pub fn is_running(&self, game_id: i64) -> bool {
        self.running
            .get(&game_id)
            .is_some_and(|run| launcher::is_running(Some(&run.process)))
    }

    /// 游戏这一局已经玩了多久（秒）；没在运行时为 0。
    /// Seconds played in the current run; 0 when not running.
    pub fn current_seconds(&self, game_id: i64) -> i64 {
        self.running
            .get(&game_id)
            .map_or(0, |run| (now() - run.started_at).max(0))
    }

    /// 运行中的游戏的编号，按字典序。
    /// Ids of the running games, in ascending order.
    pub fn running_ids(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self.running.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// 请求游戏退出（发 SIGTERM）。会话记录在进程真正退出后由收尾处理。游戏没在
    /// 运行时返回 `false`。
    ///
    /// Asks the game to exit (sends SIGTERM). The session record is handled
    /// once the process has really exited. Returns `false` when the game is
    /// not running.
    pub fn stop(&self, game_id: i64) -> bool {
        let Some(run) = self.running.get(&game_id) else {
            return false;
        };
        if !launcher::is_running(Some(&run.process)) {
            return false;
        }
        run.process.send_signal(libc::SIGTERM);
        true
    }
}

/// 结束一条会话记录并把时长记到游戏上。
/// Closes a session record and adds its length to the game.
fn close_session(run: &Run, seconds: i64, ended: i64) {
    let row = run.session_row;
    let game_id = run.game.id;
    bookkeeping(move |db| {
        if let Some(row) = row {
            let _ = db.end_session(row, seconds, ended);
        }
        let _ = db.add_playtime(game_id, seconds, ended);
    });
}

/// 用共用的数据库做记账。数据库不可用或写入失败都忽略：计时是锦上添花，不该
/// 因此不让玩游戏。
///
/// Does bookkeeping on the shared database. An unavailable database or a
/// failed write is ignored: tracking is a nicety and must not keep anyone
/// from playing.
fn bookkeeping(action: impl FnOnce(&db::Database)) {
    let _ = db::with_shared(action);
}

/// 现在的时刻（Unix 秒）。Now, in Unix seconds.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::model::GameStatus;
    use crate::testsupport::ScratchDir;
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    /// 假的"播放器"睡多久。How long the fake "player" sleeps.
    const SHORT_RUN: &str = "exec sleep 1.1";
    const LONG_RUN: &str = "exec sleep 30";

    /// 打开进程共用的数据库（整个测试进程只开一次）。
    /// Opens the process-wide database (once for the whole test process).
    fn ensure_shared_database() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            db::init_shared(":memory:").expect("open the shared database");
        });
    }

    /// 测试环境：一个由当前线程独占的主循环、退出通知的记录，以及一个加进数据库
    /// 的游戏。
    ///
    /// The test environment: a main loop owned by this thread, a record of
    /// exit notifications and a game added to the database.
    struct Harness {
        context: glib::MainContext,
        exited: Rc<RefCell<Vec<i64>>>,
        game_id: i64,
        _scratch: ScratchDir,
    }

    impl Harness {
        fn new(tag: &str) -> Self {
            ensure_shared_database();
            let scratch = ScratchDir::new(tag);
            let path = scratch.join("game");
            std::fs::create_dir_all(&path).unwrap();
            // 每个测试一条路径互不相同的记录，共用一个数据库也互不干扰。
            // Each test gets a record with its own path, so that they do not
            // disturb each other in the shared database.
            let game_id = db::with_shared(|db| {
                db.add_game(&Game {
                    path: path.to_string_lossy().into_owned(),
                    name: tag.to_owned(),
                    ..Default::default()
                })
            })
            .expect("the database is available")
            .expect("add the game");
            Self {
                context: glib::MainContext::new(),
                exited: Rc::new(RefCell::new(Vec::new())),
                game_id,
                _scratch: scratch,
            }
        }

        fn game(&self) -> Game {
            db::with_shared(|db| db.game_by_id(self.game_id))
                .unwrap()
                .unwrap()
                .expect("the game is in the database")
        }

        /// 造一个假的可执行文件当"播放器"，内容是 `script`。
        /// Makes a fake executable to act as the "player", running `script`.
        fn player(&self, script: &str) -> PathBuf {
            let path = self._scratch.join("player.sh");
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            let mut permissions = std::fs::metadata(&path).unwrap().permissions();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                permissions.set_mode(0o755);
            }
            std::fs::set_permissions(&path, permissions).unwrap();
            path
        }

        /// 一个用假播放器的记录器。
        /// A tracker that uses a fake player.
        fn tracker(&self, player: Option<PathBuf>) -> PlaytimeTracker {
            let exited = Rc::clone(&self.exited);
            PlaytimeTracker::new(move |game_id| exited.borrow_mut().push(game_id))
                .with_player_finder(move |_| player.clone())
        }

        fn defaults() -> LaunchDefaults {
            LaunchDefaults {
                width: 1280,
                height: 720,
                auto_upload: false,
            }
        }

        fn has_exited(&self) -> bool {
            self.exited.borrow().contains(&self.game_id)
        }

        /// 推进主循环，直到条件满足或超时。
        /// Pumps the main loop until the condition holds or time is up.
        fn pump_until(&self, mut done: impl FnMut() -> bool) {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !done() {
                // 子进程退出的通知靠 SIGCHLD，GLib 把它的信号源挂在全局主循环上，
                // 所以除了自己的主循环还要推进全局的那个。
                //
                // Exit notifications come through SIGCHLD, and GLib keeps its
                // signal source on the global main loop, so that one has to
                // be pumped besides our own.
                while self.context.iteration(false) {}
                while glib::MainContext::default().iteration(false) {}
                assert!(Instant::now() < deadline, "timed out");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// 推进到游戏进程退出、通知送达。
        /// Pumps until the game process exited and the notice arrived.
        fn wait_for_exit(&self) {
            self.pump_until(|| self.has_exited());
        }

        /// 在独占的主循环里运行 `test`。
        /// Runs `test` on the main loop owned by this thread.
        fn run(&self, test: impl FnOnce(&Harness)) {
            // with_thread_default 会先取得主循环的所有权，这正是需要的：等待子进程的
            // 代码只能挂在当前线程拥有的主循环上。
            //
            // with_thread_default acquires the main loop first, which is
            // exactly what is needed: the code waiting for a child can only
            // live on a main loop this thread owns.
            self.context
                .with_thread_default(|| test(self))
                .expect("own the main context");
        }
    }

    fn sessions(harness: &Harness) -> Vec<crate::model::Session> {
        db::with_shared(|db| db.sessions_for_game(harness.game_id, 10))
            .unwrap()
            .expect("read the sessions")
    }

    #[test]
    fn launch_errors_carry_the_cpp_codes() {
        assert_eq!(LaunchError::AlreadyRunning.code(), "already running");
        assert_eq!(
            LaunchError::PlayerNotFound { ons: false }.code(),
            "player-not-found"
        );
        assert_eq!(
            LaunchError::PlayerNotFound { ons: true }.code(),
            "onsyuri-not-found"
        );
        let failed = LaunchError::SpawnFailed("no such file".to_owned());
        assert_eq!(failed.code(), "spawn-failed");
        // 显示出来时带上 GLib 的原因，其余只显示代码。
        // Shown with GLib's reason; the others show just the code.
        assert_eq!(failed.to_string(), "spawn-failed: no such file");
        assert_eq!(LaunchError::AlreadyRunning.to_string(), "already running");
    }

    #[test]
    fn a_missing_player_is_reported_without_leaving_a_session() {
        let harness = Harness::new("playtime-missing");
        harness.run(|harness| {
            let mut tracker = harness.tracker(None);
            let game = harness.game();
            assert_eq!(
                tracker.launch(&game, &Harness::defaults()),
                Err(LaunchError::PlayerNotFound { ons: false })
            );

            // 指定了 ONS 引擎的游戏找的是 onsyuri。
            // A game set to the ONS engine looks for onsyuri.
            let ons = Game {
                engine: GameEngine::Ons.as_i32(),
                ..game.clone()
            };
            assert_eq!(
                tracker.launch(&ons, &Harness::defaults()),
                Err(LaunchError::PlayerNotFound { ons: true })
            );
            // 没启动成功，就不该留下打开的会话。
            // Nothing started, so no session may be left open.
            assert!(sessions(harness).is_empty());
            assert!(tracker.running_ids().is_empty());
        });
    }

    #[test]
    fn a_spawn_failure_closes_the_session() {
        let harness = Harness::new("playtime-spawn");
        harness.run(|harness| {
            // "播放器"是个不存在的路径。
            // The "player" is a path that does not exist.
            let mut tracker = harness.tracker(Some(PathBuf::from("/nonexistent/kirisame-player")));
            let game = harness.game();
            let error = tracker.launch(&game, &Harness::defaults()).unwrap_err();
            assert!(
                matches!(&error, LaunchError::SpawnFailed(message) if !message.is_empty()),
                "{error:?}"
            );
            // 会话已经按 0 秒关掉，时长没有增加。
            // The session is closed at 0 seconds and no time was added.
            let sessions = sessions(harness);
            assert_eq!(sessions.len(), 1);
            assert_eq!(sessions[0].seconds, 0);
            assert!(sessions[0].ended_at >= sessions[0].started_at);
            assert!(!harness.has_exited());
            assert!(!tracker.is_running(game.id));
            assert!(tracker.running_ids().is_empty());
        });
    }

    #[test]
    fn a_game_is_timed_until_it_exits() {
        let harness = Harness::new("playtime-timed");
        harness.run(|harness| {
            let mut tracker = harness.tracker(Some(harness.player(SHORT_RUN)));
            let game = Game {
                win_w: 0,
                win_h: 0,
                ..harness.game()
            };
            tracker
                .launch(&game, &Harness::defaults())
                .expect("launch the game");
            let id = game.id;
            assert!(tracker.is_running(id));
            assert_eq!(tracker.running_ids(), [id]);

            // 刚启动：会话开着，状态已经是"在玩"。
            // Just started: the session is open and the status is already
            // "Playing".
            let open = sessions(harness);
            assert_eq!(open.len(), 1);
            assert_eq!((open[0].seconds, open[0].ended_at), (0, 0));
            assert_eq!(harness.game().status_kind(), Some(GameStatus::Playing));

            harness.wait_for_exit();
            // 进程退出了但还没收尾：现在不算运行中。
            // The process exited but was not wrapped up yet: no longer
            // counted as running.
            assert!(!tracker.is_running(id));

            let seconds = tracker.finish(id).expect("the game was running");
            assert!(
                seconds >= 1,
                "the fake player sleeps 1.1 seconds, got {seconds}"
            );
            // 收尾之后会话结束，时长记到游戏上。
            // After wrapping up the session is closed and the time is on the
            // game.
            let closed = sessions(harness);
            assert_eq!(closed.len(), 1);
            assert_eq!(closed[0].seconds, seconds);
            assert!(closed[0].ended_at > 0);
            let stored = harness.game();
            assert_eq!(stored.total_seconds, seconds);
            assert!(stored.last_played > 0);
            // 再收尾一次什么也不做。
            // Wrapping up again does nothing.
            assert_eq!(tracker.finish(id), None);
            assert_eq!(tracker.current_seconds(id), 0);
            assert!(!tracker.stop(id));
        });
    }

    #[test]
    fn a_running_game_cannot_be_started_twice_and_can_be_stopped() {
        let harness = Harness::new("playtime-stop");
        harness.run(|harness| {
            let mut tracker = harness.tracker(Some(harness.player(LONG_RUN)));
            let game = harness.game();
            let id = game.id;
            tracker
                .launch(&game, &Harness::defaults())
                .expect("launch the game");

            // 第二次启动被拒绝，也没有多出一条会话。
            // A second launch is refused and no extra session appears.
            assert_eq!(
                tracker.launch(&game, &Harness::defaults()),
                Err(LaunchError::AlreadyRunning)
            );
            assert_eq!(sessions(harness).len(), 1);

            assert!(
                tracker.stop(id),
                "the game is running, so it can be stopped"
            );
            harness.wait_for_exit();
            let seconds = tracker.finish(id).expect("the game was running");
            assert_eq!(sessions(harness)[0].seconds, seconds);
            // 不在运行的游戏没法再停。
            // A game that is not running cannot be stopped again.
            assert!(!tracker.stop(id));
            assert!(!tracker.stop(999_999));
        });
    }

    #[test]
    fn the_heartbeat_keeps_the_session_current() {
        let harness = Harness::new("playtime-heartbeat");
        harness.run(|harness| {
            let mut tracker = harness.tracker(Some(harness.player(LONG_RUN)));
            let game = harness.game();
            let id = game.id;
            tracker
                .launch(&game, &Harness::defaults())
                .expect("launch the game");

            // 玩 1.1 秒之后来一次心跳。
            // One heartbeat after playing for 1.1 seconds.
            let started = Instant::now();
            harness.pump_until(|| started.elapsed() >= Duration::from_millis(1100));
            assert!(tracker.current_seconds(id) >= 1);
            tracker.heartbeat();

            // 会话的时长刷新了，但还开着；时长要等收尾才记到游戏上。
            // The session length is refreshed but still open; the time goes
            // onto the game only when it is wrapped up.
            let session = &sessions(harness)[0];
            assert!(session.seconds >= 1);
            assert_eq!(session.ended_at, 0);
            assert_eq!(harness.game().total_seconds, 0);
            assert!(!harness.has_exited());

            assert!(tracker.stop(id));
            harness.wait_for_exit();
            let seconds = tracker.finish(id).expect("the game was running");
            assert!(seconds >= session.seconds);
            assert_eq!(harness.game().total_seconds, seconds);
        });
    }

    #[test]
    fn shutdown_leaves_a_running_game_open_and_closes_an_exited_one() {
        // 还在运行的游戏：记录保持打开，带着最后一次刷新的时长。
        // A game still running: the record stays open with its last refreshed
        // length.
        let running = Harness::new("playtime-shutdown-running");
        running.run(|harness| {
            let mut tracker = harness.tracker(Some(harness.player(LONG_RUN)));
            let game = harness.game();
            let id = game.id;
            tracker
                .launch(&game, &Harness::defaults())
                .expect("launch the game");
            let started = Instant::now();
            harness.pump_until(|| started.elapsed() >= Duration::from_millis(1100));
            // 结束之后进程还在跑，留着句柄好把它清掉。
            // The process outlives the tracker; keep a handle to clean it up.
            let process = tracker.running[&id].process.clone();
            tracker.shutdown();

            assert!(tracker.running_ids().is_empty());
            let session = &sessions(harness)[0];
            assert!(session.seconds >= 1);
            assert_eq!(session.ended_at, 0, "still open");
            assert_eq!(harness.game().total_seconds, 0);
            process.send_signal(libc::SIGKILL);
        });

        // 已经退出、还没收尾的游戏：按实际时长收尾。
        // A game that exited before the shutdown: closed with its real length.
        let exited = Harness::new("playtime-shutdown-exited");
        exited.run(|harness| {
            let mut tracker = harness.tracker(Some(harness.player(SHORT_RUN)));
            let game = harness.game();
            tracker
                .launch(&game, &Harness::defaults())
                .expect("launch the game");
            harness.pump_until(|| !tracker.is_running(game.id));
            tracker.shutdown();
            assert!(tracker.running_ids().is_empty());
            let session = &sessions(harness)[0];
            assert!(session.ended_at > 0);
            assert_eq!(harness.game().total_seconds, session.seconds);
            // 之后到达的退出通知再收尾也什么都不做。
            // The exit notice that arrives afterwards wraps up nothing.
            harness.wait_for_exit();
            assert_eq!(tracker.finish(game.id), None);
        });
    }
}
