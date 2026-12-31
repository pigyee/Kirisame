// SPDX-License-Identifier: AGPL-3.0-only
//! 存档的云端同步（WebDAV）。对应 C++ 版的 `SyncService.cpp`。
//!
//! 每个游戏的存档范围被打包成一个 `saves.tar`，上传到 `<远端基路径>/<VNDB 编号>/saves.tar`。
//! 没有 VNDB 编号的游戏用内部编号加 `g` 前缀（`g12`），不会和早期"一个文件一个远端路径"
//! 的布局留下的纯数字文件夹撞名。
//!
//! 吉里吉里的游戏把存档写在游戏目录里（见引擎的 `LinuxUtils.cpp`），所以压缩包解回来
//! 的目标也是游戏目录。以 `.xp3` 文件形式加入的游戏以它所在的文件夹为准。ONS 游戏的
//! 存档同样在游戏目录里，只是文件名不同：引擎是 ONS 时，默认范围会加上 onsyuri 自己
//! 写的那几个文件（见 [`ONS_PATTERNS`]）。
//!
//! 打包、解包都调用系统的 `tar`：文件清单从标准输入喂给它，子进程的工作目录是游戏
//! 目录，压缩包里存的是相对路径，解包时原样长回目录树，修改时间也保留。
//!
//! 所有函数都是阻塞的，放到后台线程调用；[`sync_async`] 这样的异步包装会在界面线程
//! 里回调结果。
//!
//! Save syncing over WebDAV; the counterpart of `SyncService.cpp` in the C++
//! version.
//!
//! The save scope of each game is packed into one `saves.tar` and uploaded to
//! `<remote base>/<VNDB id>/saves.tar`. A game without a VNDB id uses its
//! internal id with a `g` prefix (`g12`), so it never collides with the plain
//! numeric folders left behind by the old one-file-one-path layout.
//!
//! KiriKiri games write their saves inside the game folder (see the engine's
//! `LinuxUtils.cpp`), so the archive is unpacked back into that folder. For a
//! game added as an `.xp3` file, the folder holding the file is used. ONS
//! games keep their saves in the game folder too, under other names: for an
//! ONS game the default scope gains the few files onsyuri writes itself (see
//! [`ONS_PATTERNS`]).
//!
//! Packing and unpacking call the system `tar`: the file list is fed on
//! standard input, the child runs with the game folder as its working
//! directory, the archive holds relative names, and unpacking grows the tree
//! back as it was, modification times included.
//!
//! Everything here blocks and is meant for a background thread; the
//! asynchronous wrappers such as [`sync_async`] report back on the UI
//! thread.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glob::{MatchOptions, Pattern};

use crate::db::Database;
use crate::http::{on_main, run_async};
use crate::model::{Game, GameEngine, SyncEntry};
use crate::{launcher, paths, settings, webdav::WebDavClient};

/// 远端压缩包的文件名。Name of the archive on the remote side.
pub const ARCHIVE_NAME: &str = "saves.tar";

/// 游戏没有设置存档范围时使用的默认值：逗号或换行分隔的通配符，匹配游戏目录的
/// 顶层条目，不看大小写。
///
/// The default save scope for a game without one: globs separated by commas
/// or newlines, matched against the top-level entries of the game folder,
/// case-insensitively.
pub const DEFAULT_PATTERNS: &str =
    "savedata*,save*,SaveData*,Save*,*.sav,*.rs2,Config*,kirisamePreference.xml";

/// ONS 游戏在默认范围之外还要带上的顶层条目。onsyuri 把全局进度 `envdata` 和已读
/// 标记 `kidoku.dat` 写在游戏目录里，`sav/` 是它尽力而为的存档槽位备份；槽位存档
/// `save%d.dat` 和全局旗标 `gloval.sav` 已经被默认范围里的 `save*`、`*.sav` 覆盖。
/// 脚本用 `savedir` 指定的目录没有通用名字，要在游戏详情页的范围里手工加上。
///
/// The extra top-level entries an ONS game gets on top of
/// [`DEFAULT_PATTERNS`]. onsyuri writes the global progress `envdata` and
/// the already-read flags `kidoku.dat` into the game folder and keeps a
/// best-effort copy of the slots under `sav/`; the slots themselves
/// (`save%d.dat`) and the global flags (`gloval.sav`) are already covered by
/// `save*` and `*.sav`. A folder named by the script's `savedir` has no
/// fixed name and has to be added by hand on the game's detail page.
pub const ONS_PATTERNS: &str = "envdata,kidoku.dat,sav";

/// 系统的打包程序。The system's archiver.
const TAR_PROGRAM: &str = "tar";

/// 同步方向。Direction of a sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// 本地到云端。Local to cloud.
    Upload,
    /// 云端到本地。Cloud to local.
    Download,
}

impl Direction {
    /// 写进日志时用的名字。The name used in the log.
    fn as_str(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Download => "download",
        }
    }
}

/// 同步过程中的说明文字，按发生顺序排列，给用户看的。
/// What happened during a sync, in order, for the user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncLog {
    pub messages: Vec<String>,
}

/// 一次同步或删除操作的结果。Outcome of one sync or delete operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncOutcome {
    /// 是否成功。"范围内没有存档"也算成功。
    /// Whether it succeeded. "No saves in scope" counts as success.
    pub ok: bool,
    /// 上传时是打包的文件数，下载时是恢复的文件数，删除时是删掉的文件数。
    /// Files packed (upload), files restored (download) or files removed
    /// (delete).
    pub transferred: i32,
    /// 过程说明。What happened along the way.
    pub log: SyncLog,
}

impl SyncOutcome {
    /// 只带一条说明的失败结果。A failed outcome with a single message.
    fn failed(message: impl Into<String>) -> Self {
        Self::failed_with(SyncLog {
            messages: vec![message.into()],
        })
    }

    /// 带着已有说明的失败结果。A failed outcome carrying existing messages.
    fn failed_with(log: SyncLog) -> Self {
        Self {
            ok: false,
            transferred: 0,
            log,
        }
    }
}

/// 同步时在数据库里记的账。两种实现的差别只在借用数据库多久，见
/// [`SharedStore`] 的说明。
///
/// The bookkeeping a sync keeps in the database. The two implementations
/// differ only in how long they borrow the database; see [`SharedStore`].
pub trait SyncStore {
    /// 上次同步留下的 `saves.tar` 记录；从没同步过时为 `None`。
    ///
    /// The record of the last `saves.tar` sync; `None` when never synced.
    fn archive_entry(&self, game_id: i64) -> Result<Option<SyncEntry>, String>;

    /// 用一条新的 `saves.tar` 记录替换这个游戏的全部同步记录。
    ///
    /// Replaces all sync records of the game with one new `saves.tar` record.
    fn replace_with_archive_entry(&self, game_id: i64, entry: &SyncEntry) -> Result<(), String>;
}

impl SyncStore for Database {
    fn archive_entry(&self, game_id: i64) -> Result<Option<SyncEntry>, String> {
        let entries = self
            .sync_entries(game_id)
            .map_err(|error| error.to_string())?;
        Ok(entries
            .into_iter()
            .find(|entry| entry.rel_path == ARCHIVE_NAME))
    }

    fn replace_with_archive_entry(&self, game_id: i64, entry: &SyncEntry) -> Result<(), String> {
        // 压缩包取代了早期"每个文件一条"的记录。
        // The archive takes the place of the old one-record-per-file entries.
        self.remove_sync_entries(game_id)
            .map_err(|error| error.to_string())?;
        self.put_sync_entry(game_id, entry)
            .map_err(|error| error.to_string())
    }
}

/// 进程共用的数据库。每记一笔账只借用一瞬间，等待网络的时候不占着它：否则界面
/// 线程只要碰一次数据库，就会卡到同步结束。
///
/// The process-wide database. It is borrowed for an instant per entry and is
/// not held while waiting on the network; otherwise the UI thread would stall
/// until the sync ends the first time it touched the database.
pub struct SharedStore;

impl SyncStore for SharedStore {
    fn archive_entry(&self, game_id: i64) -> Result<Option<SyncEntry>, String> {
        crate::db::with_shared(|db| db.archive_entry(game_id))
            .ok_or_else(|| "database is not available".to_owned())?
    }

    fn replace_with_archive_entry(&self, game_id: i64, entry: &SyncEntry) -> Result<(), String> {
        crate::db::with_shared(|db| db.replace_with_archive_entry(game_id, entry))
            .ok_or_else(|| "database is not available".to_owned())?
    }
}

/// 存档同步服务：带着 WebDAV 连接信息、远端基路径和临时目录。
///
/// 正常使用时用 [`SyncService::from_settings`] 从设置里创建。
///
/// The save-sync service: the WebDAV connection, the remote base folder and
/// the scratch directory.
///
/// In normal use, create it from the settings with
/// [`SyncService::from_settings`].
#[derive(Clone)]
pub struct SyncService {
    /// 没配置 WebDAV 时为 `None`。`None` when WebDAV is not configured.
    dav: Option<WebDavClient>,
    /// 远端基路径（相对 WebDAV 地址），如 `kirisame-saves`。
    /// Remote base folder, relative to the WebDAV address, e.g.
    /// `kirisame-saves`.
    base: String,
    /// 打包、解包用的临时目录。Scratch directory for packing and unpacking.
    tmp_dir: PathBuf,
    /// 重试之前的等待。测试时换成只记录不等待的。
    /// The wait before a retry; tests swap in one that only records.
    sleep: Arc<dyn Fn(Duration) + Send + Sync>,
}

impl SyncService {
    /// 按设置创建服务：WebDAV 地址、用户名、密码和远端基路径都取自设置。
    ///
    /// Creates the service from the settings: the WebDAV address, user name,
    /// password and remote base folder all come from there.
    pub fn from_settings(db: &Database) -> Self {
        Self::with(
            Self::dav_from_settings(db),
            &settings::webdav_base(db),
            paths::sync_tmp_dir(),
        )
    }

    /// 按设置创建 WebDAV 客户端；没有填服务器地址时为 `None`。设置页的"测试连接"
    /// 也用它。
    ///
    /// Creates the WebDAV client from the settings, or `None` without a server
    /// address. The "test connection" button of the settings page uses it as
    /// well.
    pub fn dav_from_settings(db: &Database) -> Option<WebDavClient> {
        let mut address = settings::get(db, settings::keys::WEBDAV_URL, "");
        // 去掉结尾的斜杠；`WebDavClient::new` 会补上恰好一个。
        // Drop trailing slashes; `WebDavClient::new` adds exactly one back.
        while address.len() > 1 && address.ends_with('/') {
            address.pop();
        }
        (!address.is_empty()).then(|| {
            WebDavClient::new(
                &address,
                settings::get(db, settings::keys::WEBDAV_USER, ""),
                settings::get(db, settings::keys::WEBDAV_PASS, ""),
            )
        })
    }

    /// 直接给出各部分来创建服务，用于测试。
    ///
    /// Creates the service from its parts; for tests.
    pub fn with(dav: Option<WebDavClient>, base: &str, tmp_dir: impl Into<PathBuf>) -> Self {
        Self {
            dav,
            base: base.to_owned(),
            tmp_dir: tmp_dir.into(),
            sleep: Arc::new(std::thread::sleep),
        }
    }

    /// 换一种"等待"方式。测试时用它避免真的等上几秒。
    ///
    /// Replaces the way of waiting; tests use it to avoid real seconds.
    pub fn with_sleep(mut self, sleep: Arc<dyn Fn(Duration) + Send + Sync>) -> Self {
        self.sleep = sleep;
        self
    }

    /// 游戏在远端的文件夹（相对 WebDAV 地址）：有 VNDB 编号就用它，否则用 `g<编号>`。
    ///
    /// The game's remote folder, relative to the WebDAV address: the VNDB id
    /// when there is one, else `g<id>`.
    pub fn remote_dir(&self, game: &Game) -> String {
        let leaf = if game.vndb_id.is_empty() {
            format!("g{}", game.id)
        } else {
            game.vndb_id.clone()
        };
        format!("{}/{}", self.base, leaf)
    }

    /// 把游戏的存档上传到云端，或者从云端恢复回来。阻塞调用。
    ///
    /// Uploads the game's saves to the cloud, or restores them from it.
    /// Blocks.
    pub fn sync(&self, store: &impl SyncStore, game: &Game, direction: Direction) -> SyncOutcome {
        let mut log = SyncLog::default();
        let Some(dav) = &self.dav else {
            log.messages.push("WebDAV is not configured".to_owned());
            return SyncOutcome::failed_with(log);
        };
        // 临时压缩包放在游戏目录之外，打包时不会把自己打进去，也不会落进同步范围。
        //
        // The temporary archive lives outside the game folder, so packing
        // never includes the archive itself and it never lands in the scope.
        let _ = paths::create_private_dir(&self.tmp_dir);
        let remote_dir = self.remote_dir(game);
        let locations = Locations {
            local_dir: local_game_dir(&game.path).unwrap_or_default(),
            remote_tar: format!("{remote_dir}/{ARCHIVE_NAME}"),
            remote_dir,
            tmp_tar: self.tmp_dir.join(format!("game-{}.tar", game.id)),
        };

        // 约定沿用 C++ 版：-1 表示失败，其余是传输的文件数。
        // The C++ convention is kept: -1 means failure, anything else is the
        // number of files transferred.
        let transferred = match direction {
            Direction::Upload => self.upload(store, dav, game, &locations, &mut log),
            Direction::Download => self.download(store, dav, game, &locations, &mut log),
        };
        let _ = fs::remove_file(&locations.tmp_tar);
        SyncOutcome {
            ok: transferred >= 0,
            transferred: transferred.max(0),
            log,
        }
    }

    /// 上传的各个步骤，每个失败点都写明原因。
    ///
    /// The steps of an upload; every point of failure says why.
    fn upload(
        &self,
        store: &impl SyncStore,
        dav: &WebDavClient,
        game: &Game,
        locations: &Locations,
        log: &mut SyncLog,
    ) -> i32 {
        let scope = Scope::of(game);
        let files = scope.collect(&locations.local_dir, false);
        // 目录条目也打进包里，空文件夹才能原样恢复。
        // Directory entries go into the archive too, so that empty folders
        // come back as they were.
        let entries = scope.collect(&locations.local_dir, true);
        if files.is_empty() {
            log.messages.push("no save files found in scope".to_owned());
            return 0;
        }
        if let Err(error) = tar_create(&locations.local_dir, &entries, &locations.tmp_tar) {
            log.messages.push(format!("pack saves.tar: {error}"));
            return -1;
        }
        let Some((_, packed_bytes)) = file_state(&locations.tmp_tar) else {
            log.messages.push("packed archive is missing".to_owned());
            return -1;
        };

        // 先确保远端的文件夹都在。
        // Make sure the remote folders exist first.
        if let Err(error) = dav.mkdir_deep(&locations.remote_dir) {
            log.messages.push(format!(
                "cannot create remote folder {}: {error}",
                locations.remote_dir
            ));
            return -1;
        }
        // AList/OpenList 会缓存目录列表：刚建好的文件夹对紧接着的 PUT 来说可能还
        // 不存在，于是返回 409。先请它刷新一下缓存，再在上传时对 409 重试。
        //
        // AList/OpenList cache their folder listings: a folder created a
        // moment ago may be invisible to the very next PUT, which then fails
        // with 409. Ask for a cache refresh first, then retry the upload on
        // a 409.
        let _ = dav.refresh_listing(&locations.remote_dir);

        let mut error = upload_error(dav, &locations.tmp_tar, &locations.remote_tar);
        // 只有 409 才重试，每次等的时间逐次加长（2、4、6 秒）。
        // Only a 409 is retried, waiting a little longer each time (2, 4, 6
        // seconds).
        for attempt in 1..=3_u64 {
            if !error.contains("HTTP 409") {
                break;
            }
            (self.sleep)(Duration::from_secs(attempt * 2));
            error = upload_error(dav, &locations.tmp_tar, &locations.remote_tar);
        }
        if !error.is_empty() {
            log.messages.push(format!("upload saves.tar: {error}"));
            return -1;
        }

        // 记账：本地存档里最新的修改时间，两端都记它（服务器那边的只是尽力而为的
        // 估计）。
        //
        // Bookkeeping: the newest modification time among the local saves is
        // recorded for both ends (the remote one is only a best-effort
        // guess).
        let entry = SyncEntry {
            rel_path: ARCHIVE_NAME.to_owned(),
            local_mtime: newest_mtime(&locations.local_dir, &files),
            remote_mtime: newest_mtime(&locations.local_dir, &files),
            size: packed_bytes,
        };
        self.record(store, game, &entry, log);
        log.messages.push(format!(
            "packed {} file(s) and {} folder(s) into {ARCHIVE_NAME} ({} KiB)",
            files.len(),
            entries.len() - files.len(),
            packed_bytes / 1024
        ));
        files.len() as i32
    }

    /// 下载的各个步骤，每个失败点都写明原因。
    ///
    /// The steps of a download; every point of failure says why.
    fn download(
        &self,
        store: &impl SyncStore,
        dav: &WebDavClient,
        game: &Game,
        locations: &Locations,
        log: &mut SyncLog,
    ) -> i32 {
        if let Err(error) = dav.download_file(&locations.remote_tar, &locations.tmp_tar) {
            log.messages.push(format!(
                "download saves.tar: {error} (nothing uploaded yet?)"
            ));
            return -1;
        }
        let Some((archive_mtime, archive_bytes)) = file_state(&locations.tmp_tar) else {
            log.messages
                .push("downloaded archive is missing".to_owned());
            return -1;
        };

        // 冲突提示：上次同步之后本地存档又改过，而它们马上要被云端版本覆盖。
        //
        // Conflict notice: the local saves changed since the last sync, and
        // the remote archive is about to overwrite them.
        if let Ok(Some(previous)) = store.archive_entry(game.id) {
            let local = Scope::of(game).collect(&locations.local_dir, false);
            if newest_mtime(&locations.local_dir, &local) > previous.local_mtime {
                log.messages.push(
                    "conflict: local save changes are newer than the last sync; the remote \
                     archive overwrites them"
                        .to_owned(),
                );
            }
        }

        if let Err(error) = tar_extract(&locations.tmp_tar, &locations.local_dir) {
            log.messages.push(format!("unpack saves.tar: {error}"));
            return -1;
        }
        let entry = SyncEntry {
            rel_path: ARCHIVE_NAME.to_owned(),
            local_mtime: archive_mtime,
            remote_mtime: archive_mtime,
            size: archive_bytes,
        };
        self.record(store, game, &entry, log);
        Scope::of(game).collect(&locations.local_dir, false).len() as i32
    }

    /// 写入同步记录；写不进去只在说明里提一句，因为传输本身已经成功了。
    ///
    /// Writes the sync record; when that fails it is only mentioned in the
    /// log, because the transfer itself already succeeded.
    fn record(&self, store: &impl SyncStore, game: &Game, entry: &SyncEntry, log: &mut SyncLog) {
        if let Err(error) = store.replace_with_archive_entry(game.id, entry) {
            log.messages
                .push(format!("sync state not recorded: {error}"));
        }
    }

    /// 删除云端的存档压缩包。从没同步过也算成功（服务器回 404）。阻塞调用。
    ///
    /// Deletes the remote save archive. Never having synced counts as success
    /// (the server answers 404). Blocks.
    pub fn delete_remote_saves(&self, game: &Game) -> SyncOutcome {
        let mut log = SyncLog::default();
        let Some(dav) = &self.dav else {
            log.messages.push("WebDAV is not configured".to_owned());
            return SyncOutcome::failed_with(log);
        };
        let remote_tar = format!("{}/{ARCHIVE_NAME}", self.remote_dir(game));
        if let Err(error) = dav.remove(&remote_tar) {
            log.messages.push(error);
            return SyncOutcome::failed_with(log);
        }
        log.messages.push(format!("deleted {remote_tar}"));
        SyncOutcome {
            ok: true,
            transferred: 0,
            log,
        }
    }
}

/// 一次同步里各个路径的落点。Where things live during one sync.
struct Locations {
    /// 游戏文件夹。The game folder.
    local_dir: PathBuf,
    /// 远端的游戏文件夹，相对 WebDAV 地址。
    /// The game's remote folder, relative to the WebDAV address.
    remote_dir: String,
    /// 远端压缩包，相对 WebDAV 地址。
    /// The remote archive, relative to the WebDAV address.
    remote_tar: String,
    /// 本地的临时压缩包。The local temporary archive.
    tmp_tar: PathBuf,
}

/// 上传一次，失败时给出原因，成功时是空串。
/// Uploads once; gives the reason on failure and an empty string on success.
fn upload_error(dav: &WebDavClient, tmp_tar: &Path, remote_tar: &str) -> String {
    dav.upload_file(tmp_tar, remote_tar)
        .err()
        .unwrap_or_default()
}

/// 删除本地存档范围内的所有文件（游戏目录里匹配范围的文件，包括子目录里的）。
/// 阻塞调用。`transferred` 是删掉的文件数。
///
/// Deletes every file in the local save scope (matching files of the game
/// folder, subfolders included). Blocks. `transferred` is the number of files
/// removed.
pub fn delete_local_saves(game: &Game) -> SyncOutcome {
    let mut log = SyncLog::default();
    let Some(dir) = local_game_dir(&game.path) else {
        log.messages.push("game folder not found".to_owned());
        return SyncOutcome::failed_with(log);
    };
    let files = Scope::of(game).collect(&dir, false);
    if files.is_empty() {
        log.messages.push("no save files in scope".to_owned());
        return SyncOutcome {
            ok: true,
            transferred: 0,
            log,
        };
    }
    let mut removed = 0;
    for rel in files {
        match fs::remove_file(dir.join(&rel)) {
            Ok(()) => {
                removed += 1;
                log.messages.push(format!("deleted {rel}"));
            }
            // 列出来之后文件已经不在了：不算错。
            // The file vanished after being listed: not an error.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => log.messages.push(format!("delete {rel}: {error}")),
        }
    }
    SyncOutcome {
        ok: true,
        transferred: removed,
        log,
    }
}

/// [`SyncService::sync`] 的异步形式：在后台线程同步，然后在界面线程里调用 `done`。
/// 无论成败都会往同步日志（见 [`paths::sync_log_path`]）里追加一条：提示条上的
/// 文字没法复制，用户要看完整的原因得打开日志。
///
/// The asynchronous form of [`SyncService::sync`]: syncs on a background
/// thread, then calls `done` on the UI thread. A line is appended to the sync
/// log (see [`paths::sync_log_path`]) whether it succeeded or not: the text
/// of a toast cannot be copied, and the full story is in the log.
pub fn sync_async(
    game: Game,
    direction: Direction,
    done: impl FnOnce(SyncOutcome) + Send + 'static,
) {
    let Some(service) = crate::db::with_shared(SyncService::from_settings) else {
        on_main(move || done(SyncOutcome::failed("database is not available")));
        return;
    };
    run_async(
        move || {
            let outcome = service.sync(&SharedStore, &game, direction);
            let log_path = paths::sync_log_path();
            if let Err(error) = append_sync_log(&log_path, &game, direction, &outcome) {
                eprintln!(
                    "kirisame-library: cannot write {}: {error}",
                    log_path.display()
                );
            }
            outcome
        },
        done,
    );
}

/// [`delete_local_saves`] 的异步形式。The asynchronous form of
/// [`delete_local_saves`].
pub fn delete_local_saves_async(game: Game, done: impl FnOnce(SyncOutcome) + Send + 'static) {
    run_async(move || delete_local_saves(&game), done);
}

/// [`SyncService::delete_remote_saves`] 的异步形式。
///
/// The asynchronous form of [`SyncService::delete_remote_saves`].
pub fn delete_remote_saves_async(game: Game, done: impl FnOnce(SyncOutcome) + Send + 'static) {
    let Some(service) = crate::db::with_shared(SyncService::from_settings) else {
        on_main(move || done(SyncOutcome::failed("database is not available")));
        return;
    };
    run_async(move || service.delete_remote_saves(&game), done);
}

/// 对一批游戏要做的同一件事：上传、下载，或者删掉云端、本地的存档。
///
/// One thing to do to a whole batch of games: upload, download, or delete
/// the saves on the cloud or on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchOp {
    Upload,
    Download,
    DeleteRemote,
    DeleteLocal,
}

impl BatchOp {
    /// 写进同步日志的动作名。The name written to the sync log.
    fn log_name(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Download => "download",
            Self::DeleteRemote => "delete-remote",
            Self::DeleteLocal => "delete-local",
        }
    }

    /// 是否要连 WebDAV 服务器。Whether the WebDAV server is needed.
    fn uses_remote(self) -> bool {
        !matches!(self, Self::DeleteLocal)
    }
}

/// 批量操作的结果：成了几个、败了几个。每条失败的原因在同步日志里。
///
/// The outcome of a batch: how many succeeded and how many failed. The
/// reason of each failure is in the sync log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatchResult {
    pub ok: usize,
    pub failed: usize,
}

/// 在后台对 `games` 逐个执行 `op`，一个接一个，每个都记进同步日志，全部做完后把
/// 总数交给 `done`（在界面线程上）。
///
/// 一个游戏失败不影响后面的游戏。
///
/// Runs `op` on every one of `games` in the background, one after another,
/// logs each to the sync log and hands the totals to `done` (on the UI
/// thread).
///
/// A failing game does not stop the ones after it.
pub fn run_batch_async(
    games: Vec<Game>,
    op: BatchOp,
    done: impl FnOnce(BatchResult) + Send + 'static,
) {
    // 只删本地存档时用不着服务器，也就不碰数据库。
    //
    // Deleting local saves needs no server, so the database is not touched.
    if !op.uses_remote() {
        run_async(move || run_local_batch(&games, op), done);
        return;
    }
    // 客户端在借数据库的一小会儿里建好，之后联网时不再占着数据库。
    //
    // The client is built while the database is borrowed and is not held
    // during the network calls.
    let Some(service) = crate::db::with_shared(SyncService::from_settings) else {
        on_main(move || {
            done(BatchResult {
                ok: 0,
                failed: games.len(),
            })
        });
        return;
    };
    run_async(move || run_remote_batch(&service, &games, op), done);
}

/// [`run_batch_async`] 里不连服务器的部分。The part of [`run_batch_async`]
/// that needs no server.
fn run_local_batch(games: &[Game], op: BatchOp) -> BatchResult {
    let log_path = paths::sync_log_path();
    let mut result = BatchResult::default();
    for game in games {
        // 走到这里时 `op` 只可能是 DeleteLocal。
        // `op` can only be DeleteLocal here.
        let outcome = match op {
            BatchOp::DeleteLocal => delete_local_saves(game),
            _ => continue,
        };
        count_and_log(&log_path, game, op, &outcome, &mut result);
    }
    result
}

/// [`run_batch_async`] 里要连服务器的部分。The part of [`run_batch_async`]
/// that talks to the server.
fn run_remote_batch(service: &SyncService, games: &[Game], op: BatchOp) -> BatchResult {
    let log_path = paths::sync_log_path();
    let mut result = BatchResult::default();
    for game in games {
        let outcome = match op {
            BatchOp::Upload => service.sync(&SharedStore, game, Direction::Upload),
            BatchOp::Download => service.sync(&SharedStore, game, Direction::Download),
            BatchOp::DeleteRemote => service.delete_remote_saves(game),
            // 本地删除不连服务器，走不到这里。
            // Local deletion needs no server and never comes here.
            BatchOp::DeleteLocal => continue,
        };
        count_and_log(&log_path, game, op, &outcome, &mut result);
    }
    result
}

/// 把一个游戏的结果记进同步日志并计数。写日志失败只打印，不影响计数。
///
/// Logs the outcome of one game to the sync log and counts it. A failing log
/// write is only printed and does not affect the count.
fn count_and_log(
    log_path: &Path,
    game: &Game,
    op: BatchOp,
    outcome: &SyncOutcome,
    result: &mut BatchResult,
) {
    if let Err(error) = append_op_log(log_path, game, op.log_name(), outcome) {
        eprintln!(
            "kirisame-library: cannot write {}: {error}",
            log_path.display()
        );
    }
    if outcome.ok {
        result.ok += 1;
    } else {
        result.failed += 1;
    }
}

/// 往同步日志里追加一条记录：每次同步一行，后面缩进跟着各条说明。
///
/// Appends one entry to the sync log: a line per sync, followed by its
/// messages, indented.
///
/// ```text
/// [2026-12-13 12:34:56] upload game #7 (沙耶之歌) -> ok, 3 file(s)
///   packed 3 file(s) and 2 folder(s) into saves.tar (4 KiB)
/// ```
pub fn append_sync_log(
    path: &Path,
    game: &Game,
    direction: Direction,
    outcome: &SyncOutcome,
) -> io::Result<()> {
    append_op_log(path, game, direction.as_str(), outcome)
}

/// [`append_sync_log`] 的一般形式：`action` 是写进日志的动作名（`upload`、
/// `delete-local` 之类），给既不是上传也不是下载的操作用。
///
/// The general form of [`append_sync_log`]: `action` is the name written to
/// the log (`upload`, `delete-local`, ...) for operations that are neither
/// an upload nor a download.
pub fn append_op_log(
    path: &Path,
    game: &Game,
    action: &str,
    outcome: &SyncOutcome,
) -> io::Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let result = if outcome.ok {
        format!("ok, {} file(s)", outcome.transferred)
    } else {
        "FAILED".to_owned()
    };
    writeln!(
        file,
        "[{}] {} game #{} ({}) -> {result}",
        local_timestamp(),
        action,
        game.id,
        game.name
    )?;
    for message in &outcome.log.messages {
        writeln!(file, "  {message}")?;
    }
    Ok(())
}

/// 本地时间，格式 `2026-12-13 12:34:56`。
/// The local time, formatted as `2026-12-13 12:34:56`.
fn local_timestamp() -> String {
    glib::DateTime::now_local()
        .and_then(|now| now.format("%Y-%m-%d %H:%M:%S"))
        .map(|text| text.to_string())
        .unwrap_or_default()
}

// ------------------------------------------------------------------ the scope

/// 通配符匹配的选项，与 C++ 版的 `fnmatch(…, FNM_CASEFOLD)` 等价：不看大小写，`.`
/// 开头的名字不作特殊处理。
///
/// Glob options equivalent to the C++ version's `fnmatch(…, FNM_CASEFOLD)`:
/// case-insensitive, and names starting with `.` are not special.
const GLOB_OPTIONS: MatchOptions = MatchOptions {
    case_sensitive: false,
    require_literal_separator: false,
    require_literal_leading_dot: false,
};

/// 一个游戏的存档范围：一组通配符，匹配游戏目录的顶层条目。
///
/// A game's save scope: a set of globs matched against the top-level entries
/// of the game folder.
struct Scope(Vec<Pattern>);

impl Scope {
    /// 游戏自己设置的范围；没设置时用 [`default_patterns`]。写坏了的通配符被丢掉，
    /// 它永远匹配不上（C++ 的 `fnmatch` 也是这样）。
    ///
    /// The game's own scope, or [`default_patterns`] when it has none. A
    /// malformed glob is dropped and never matches, as with `fnmatch` in C++.
    fn of(game: &Game) -> Self {
        let custom = !game.save_patterns.is_empty();
        let mut names = split_patterns(if custom {
            &game.save_patterns
        } else {
            DEFAULT_PATTERNS
        });
        if !custom && is_ons(game) {
            names.extend(split_patterns(ONS_PATTERNS));
        }
        Self(
            names
                .iter()
                .filter_map(|pattern| Pattern::new(pattern).ok())
                .collect(),
        )
    }

    /// 范围内的路径，相对游戏目录，按字典序。`include_dirs` 为真时包含目录条目
    /// （空目录也能进包）；否则只有文件。
    ///
    /// Paths in the scope, relative to the game folder, in lexicographic
    /// order. With `include_dirs` the directory entries are included too (so
    /// that empty folders make it into the archive); otherwise files only.
    fn collect(&self, game_dir: &Path, include_dirs: bool) -> Vec<String> {
        collect_paths(game_dir, &self.0, include_dirs)
    }
}

/// 游戏没自己设置范围时实际使用的通配符文字。界面也用它来展示默认值，所以 ONS
/// 游戏看到的默认范围已经带着 [`ONS_PATTERNS`]。
///
/// The scope text actually used for a game without one of its own. The UI
/// shows it as the default too, so an ONS game sees [`ONS_PATTERNS`] in it.
pub fn default_patterns(game: &Game) -> String {
    if is_ons(game) {
        format!("{DEFAULT_PATTERNS},{ONS_PATTERNS}")
    } else {
        DEFAULT_PATTERNS.to_owned()
    }
}

/// 是不是 ONS 游戏：以数据库里记着的引擎为准；旧条目没记（`-1`）时按路径判断，
/// 和启动游戏时一样。
///
/// Whether the game runs on the ONS engine: the engine recorded in the
/// database decides; entries too old to have one (`-1`) are told from their
/// path, exactly as when they are launched.
fn is_ons(game: &Game) -> bool {
    game.engine_kind()
        .unwrap_or_else(|| launcher::detect_engine(&game.path))
        == GameEngine::Ons
}

/// 把范围的文字拆成一个个通配符：逗号或换行分隔，空格被忽略。
///
/// Splits the scope text into globs: separated by commas or newlines, spaces
/// are ignored.
fn split_patterns(patterns: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for c in patterns.chars() {
        if c == ',' || c == '\n' || c == '\r' {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        } else if c != ' ' {
            current.push(c);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// 范围内的路径，相对 `game_dir`，按字典序。
///
/// 顶层条目要先匹配某个通配符；匹配上的文件夹里的全部文件都算在内（文件夹里的
/// 文件名不再匹配）。`include_dirs` 为真时目录本身也是一条。
///
/// 名字不是合法 UTF-8 的条目被跳过：清单是以文本形式交给 tar 的。
///
/// Paths in the scope, relative to `game_dir`, in lexicographic order.
///
/// A top-level entry has to match one of the globs first; every file inside a
/// matching folder counts (names below the top level are not matched). With
/// `include_dirs` a directory is an entry of its own.
///
/// Entries whose name is not valid UTF-8 are skipped: the list goes to tar as
/// text.
fn collect_paths(game_dir: &Path, patterns: &[Pattern], include_dirs: bool) -> Vec<String> {
    let Ok(entries) = fs::read_dir(game_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !patterns
            .iter()
            .any(|pattern| pattern.matches_with(&name, GLOB_OPTIONS))
        {
            continue;
        }
        let absolute = game_dir.join(&name);
        // 顶层条目跟随符号链接（C++ 版这里用的是 stat）。
        // Top-level entries follow symlinks (the C++ version uses stat here).
        let Ok(metadata) = fs::metadata(&absolute) else {
            continue;
        };
        if metadata.is_dir() {
            if include_dirs {
                out.push(name.clone());
            }
            walk_files(&absolute, &name, include_dirs, &mut out);
        } else if metadata.is_file() {
            out.push(name);
        }
    }
    out.sort();
    out
}

/// 把 `abs_dir` 里的全部文件收进来，路径以 `rel_prefix/` 开头。
///
/// 不跟随符号链接（C++ 版用的是 lstat）：指向文件的链接既不算文件也不算目录，
/// 直接跳过，不会跟着链接走出游戏目录。
///
/// Collects every file below `abs_dir`, with paths starting `rel_prefix/`.
///
/// Symlinks are not followed (the C++ version uses lstat): a link to a file
/// is neither a file nor a directory here and is skipped, so a link cannot
/// lead out of the game folder.
fn walk_files(abs_dir: &Path, rel_prefix: &str, include_dirs: bool, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(abs_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let rel = format!("{rel_prefix}/{name}");
        // file_type 不跟随符号链接，正是这里要的。
        // file_type does not follow symlinks, which is exactly what is
        // wanted here.
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if include_dirs {
                out.push(rel.clone());
            }
            walk_files(&abs_dir.join(&name), &rel, include_dirs, out);
        } else if file_type.is_file() {
            out.push(rel);
        }
    }
}

/// 游戏文件夹：游戏路径是目录时就是它；是 `.xp3` 文件时是它所在的文件夹（存档
/// 写在那里，引擎的约定）。路径里连一个斜杠都没有时为 `None`。
///
/// The game folder: the game path itself when it is a directory; for an
/// `.xp3` file, the folder holding it (where the saves go, by the engine's
/// convention). `None` when the path does not contain a single slash.
fn local_game_dir(game_path: &str) -> Option<PathBuf> {
    let path = Path::new(game_path);
    if path.is_dir() {
        return Some(path.to_path_buf());
    }
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

// ------------------------------------------------------------------ the files

/// 文件的修改时间（Unix 秒）和大小（字节）。
/// Modification time (Unix seconds) and size (bytes) of a file.
fn file_state(path: &Path) -> Option<(i64, i64)> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata.modified().map_or(0, unix_seconds);
    Some((modified, metadata.len() as i64))
}

/// `files` 里最新的修改时间；一个都读不到时为 0。
/// The newest modification time among `files`; 0 when none can be read.
fn newest_mtime(game_dir: &Path, files: &[String]) -> i64 {
    files
        .iter()
        .filter_map(|rel| file_state(&game_dir.join(rel)))
        .map(|(modified, _)| modified)
        .max()
        .unwrap_or(0)
}

fn unix_seconds(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

// ------------------------------------------------------------------------ tar

/// 把 `rel_paths`（相对 `game_dir`）打进 `tar_path`。路径在压缩包里保持相对，所以
/// 解包到目标目录时会原样长出目录树。
///
/// Packs `rel_paths` (relative to `game_dir`) into `tar_path`. The paths stay
/// relative in the archive, so unpacking into a destination regrows the tree
/// there as it was.
pub fn tar_create(game_dir: &Path, rel_paths: &[String], tar_path: &Path) -> Result<(), String> {
    tar_create_with(TAR_PROGRAM, game_dir, rel_paths, tar_path)
}

/// [`tar_create`]，只是打包程序可以指定（测试时用来模拟它不存在）。
///
/// [`tar_create`] with the archiver as an argument (tests use it to pretend
/// there is none).
fn tar_create_with(
    program: &str,
    game_dir: &Path,
    rel_paths: &[String],
    tar_path: &Path,
) -> Result<(), String> {
    // 清单从标准输入喂进去，带空格的文件名也安全。`--no-recursion` 是因为清单里
    // 目录和文件都列了，不让 tar 自己再把目录走一遍。
    //
    // The list goes in on standard input, which keeps names with spaces
    // safe. `--no-recursion` because the list names directories and files
    // both; tar must not walk the directories again on its own.
    let mut list = String::new();
    for rel in rel_paths {
        list.push_str(rel);
        list.push('\n');
    }
    run_tar(
        program,
        &[
            OsStr::new("-cf"),
            tar_path.as_os_str(),
            OsStr::new("--no-recursion"),
            OsStr::new("--files-from=-"),
        ],
        Some(list.as_bytes()),
        game_dir,
    )
}

/// 把 `tar_path` 解到 `dest_dir`。Unpacks `tar_path` into `dest_dir`.
pub fn tar_extract(tar_path: &Path, dest_dir: &Path) -> Result<(), String> {
    run_tar(
        TAR_PROGRAM,
        &[OsStr::new("-xf"), tar_path.as_os_str()],
        None,
        dest_dir,
    )
}

/// 在 `cwd` 里运行 tar。`stdin_data` 给出时喂给它的标准输入。失败时返回的原因里
/// 带着 tar 自己的报错。
///
/// Runs tar in `cwd`. `stdin_data`, when given, is fed to its standard input.
/// On failure the reason carries tar's own complaint.
fn run_tar(
    program: &str,
    arguments: &[&OsStr],
    stdin_data: Option<&[u8]>,
    cwd: &Path,
) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(arguments)
        .current_dir(cwd)
        .stdin(if stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("spawn tar: {error}"))?;

    // 清单可能比管道缓冲区大。放到单独的线程里写，写完线程结束、管道关闭；主线程
    // 这边同时读 tar 的输出，谁也不会把谁堵死。
    //
    // The list can be larger than the pipe buffer. It is written from a
    // separate thread, which ends and closes the pipe when done, while this
    // thread drains tar's output at the same time; neither blocks the other.
    if let Some(mut stdin) = child.stdin.take() {
        // 线程要自己持有清单的一份拷贝。
        // The thread needs its own copy of the list.
        let data = stdin_data.unwrap_or_default().to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&data);
        });
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("wait for tar: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let mut message = String::from("tar exited with an error");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim_end_matches(['\n', '\r']);
    if !stderr.is_empty() {
        message.push_str(": ");
        message.push_str(stderr);
    }
    Err(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::testsupport::{CannedServer, Reply, ScratchDir};
    use std::sync::Mutex;

    const CONFLICT: &str = "conflict: local save changes are newer than the last sync; the remote archive overwrites them";

    fn write(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// 把文件的修改时间设成 `seconds`。Sets a file's modification time.
    fn touch(path: &Path, seconds: i64) {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(seconds as u64))
            .unwrap();
    }

    /// 一个带存档的假游戏目录和一个游戏记录。
    ///
    /// A fake game folder with saves, and a game record for it.
    fn fake_game(root: &ScratchDir, id: i64, vndb_id: &str) -> (PathBuf, Game) {
        let dir = root.join(&format!("game-{id}"));
        write(&dir.join("savedata/save1.dat"), "save-one-payload");
        write(&dir.join("savedata/nested/deep.sav"), "nested-save");
        write(&dir.join("save2.sav"), "save-two-payload");
        write(&dir.join("Config/config.ini"), "[game]\nvolume=7\n");
        // 不在范围内的文件，不能进压缩包。
        // Out of scope; must stay out of the archive.
        write(&dir.join("readme.txt"), "not a save");
        fs::create_dir_all(dir.join("savedata/empty")).unwrap();
        let game = Game {
            id,
            path: dir.to_string_lossy().into_owned(),
            name: format!("game-{id}"),
            vndb_id: vndb_id.to_owned(),
            ..Default::default()
        };
        (dir, game)
    }

    /// 记录等待时间、不真的等待的 sleep。
    /// A `sleep` that records the wait instead of really waiting.
    fn recording_sleep(sleeps: &Arc<Mutex<Vec<Duration>>>) -> Arc<dyn Fn(Duration) + Send + Sync> {
        let sleeps = Arc::clone(sleeps);
        Arc::new(move |duration| {
            sleeps.lock().unwrap().push(duration);
        })
    }

    fn new_service(dav: Option<WebDavClient>, base: &str, tmp: &ScratchDir) -> SyncService {
        SyncService::with(dav, base, tmp.join("sync-tmp"))
    }

    /// 服务器收到的 PUT 请求数。How many PUTs the server received.
    fn puts(server: &CannedServer) -> usize {
        server
            .requests()
            .iter()
            .filter(|request| request.method == "PUT")
            .count()
    }

    /// 建目录和刷新都顺利，之后的响应由 `statuses` 给出。
    ///
    /// Folder creation and the refresh go fine; what comes after is up to
    /// `statuses`.
    fn folder_ready_then(statuses: &[u16]) -> CannedServer {
        let mut replies = vec![
            Reply::status(201, "Created"),
            Reply::status(201, "Created"),
            Reply::status(207, "Multi-Status").with_body("<D:multistatus xmlns:D=\"DAV:\"/>"),
        ];
        replies.extend(statuses.iter().map(|status| {
            Reply::status(
                *status,
                if *status == 409 {
                    "Conflict"
                } else {
                    "Server Error"
                },
            )
        }));
        CannedServer::start(replies)
    }

    // ---- the parts that need neither network nor database -----------------

    #[test]
    fn scope_text_is_split_into_patterns() {
        assert_eq!(split_patterns("a, b\nc\n\n, d"), ["a", "b", "c", "d"]);
        assert_eq!(split_patterns(""), Vec::<String>::new());
        assert_eq!(split_patterns(" , \n "), Vec::<String>::new());
        assert_eq!(split_patterns(DEFAULT_PATTERNS).len(), 8);
        // 自定义范围里的空格被忽略，通配符本身不能带空格。
        // Spaces in a custom scope are ignored; a glob cannot contain one.
        assert_eq!(split_patterns("Save Data*, *.sav"), ["SaveData*", "*.sav"]);
    }

    #[test]
    fn the_scope_matches_top_level_entries_case_insensitively() {
        let root = ScratchDir::new("sync-scope");
        let dir = root.path();
        for rel in [
            "savedata/save1.dat",
            "savedata/nested/deep.sav",
            "save2.sav",
            "Config/config.ini",
            "Config.ini",
            "SAVEDATA3/top.dat",
            "kirisamePreference.xml",
            "game.dat.rs2",
            "readme.txt",
            "backups/x.dat",
        ] {
            write(&dir.join(rel), "x");
        }
        fs::create_dir_all(dir.join("savedata/empty")).unwrap();
        #[cfg(unix)]
        {
            // 顶层的链接跟随（stat），文件夹里的不跟随（lstat）。
            // A top-level link is followed (stat), one inside a folder is
            // not (lstat).
            std::os::unix::fs::symlink("save2.sav", dir.join("link.sav")).unwrap();
            std::os::unix::fs::symlink("../save2.sav", dir.join("savedata/link.dat")).unwrap();
        }

        // 只有文件，按字节序排好。Files only, in byte order.
        let mut files = vec![
            "Config.ini",
            "Config/config.ini",
            "SAVEDATA3/top.dat",
            "game.dat.rs2",
            "kirisamePreference.xml",
            "save2.sav",
            "savedata/nested/deep.sav",
            "savedata/save1.dat",
        ];
        #[cfg(unix)]
        files.insert(5, "link.sav");
        // 默认的游戏没有引擎、路径也不是目录：按吉里吉里处理。
        // The default game has no engine and its path is not a folder: it is
        // treated as a KiriKiri game.
        assert_eq!(Scope::of(&Game::default()).collect(dir, false), files);
        assert_eq!(
            default_patterns(&Game::default()),
            DEFAULT_PATTERNS,
            "a KiriKiri game must not get the ONS entries"
        );

        // 加上目录条目，空目录也在内。Directory entries added, empty ones
        // included.
        let mut with_dirs = vec![
            "Config",
            "Config.ini",
            "Config/config.ini",
            "SAVEDATA3",
            "SAVEDATA3/top.dat",
            "game.dat.rs2",
            "kirisamePreference.xml",
            "save2.sav",
            "savedata",
            "savedata/empty",
            "savedata/nested",
            "savedata/nested/deep.sav",
            "savedata/save1.dat",
        ];
        #[cfg(unix)]
        with_dirs.insert(7, "link.sav");
        assert_eq!(Scope::of(&Game::default()).collect(dir, true), with_dirs);

        // 自定义范围只认它自己写的；写坏的通配符不报错，只是永远匹配不上。
        // A custom scope is all that counts; a malformed glob is no error, it
        // just never matches.
        let custom = Game {
            save_patterns: "*.txt, [broken".to_owned(),
            ..Default::default()
        };
        assert_eq!(Scope::of(&custom).collect(dir, false), ["readme.txt"]);

        // 目录不存在时得到空列表。A missing folder gives an empty list.
        assert!(
            Scope::of(&Game::default())
                .collect(&root.join("nowhere"), false)
                .is_empty()
        );
    }

    #[test]
    fn ons_games_also_carry_their_global_files() {
        let root = ScratchDir::new("sync-ons");
        let dir = root.join("ons-game");
        for rel in [
            "arc.nsa",
            "nscript.dat",
            "save0.dat",
            "save12.dat",
            "gloval.sav",
            "envdata",
            "kidoku.dat",
            "sav/save0.dat",
            "envdata.bak",
            "stdout.txt",
        ] {
            write(&dir.join(rel), "x");
        }
        let path = dir.to_string_lossy().into_owned();

        // 引擎记在数据库里的 ONS 游戏：槽位存档照旧，再加上 envdata、kidoku.dat 和
        // sav/；游戏数据和日志不在范围内。
        //
        // An ONS game with its engine recorded: the slots as before, plus
        // envdata, kidoku.dat and sav/; game data and logs stay out.
        let mut files = vec![
            "envdata",
            "gloval.sav",
            "kidoku.dat",
            "sav/save0.dat",
            "save0.dat",
            "save12.dat",
        ];
        files.sort();
        let ons = Game {
            path: path.clone(),
            engine: GameEngine::Ons.as_i32(),
            ..Default::default()
        };
        assert_eq!(Scope::of(&ons).collect(&dir, false), files);
        assert_eq!(
            default_patterns(&ons),
            format!("{DEFAULT_PATTERNS},{ONS_PATTERNS}")
        );

        // 加入时没记引擎的旧条目：按目录里的标记判断，结果相同。
        // An old entry without a recorded engine: told from the markers in
        // the folder, with the same result.
        let legacy = Game {
            path: path.clone(),
            ..Default::default()
        };
        assert_eq!(Scope::of(&legacy).collect(&dir, false), files);

        // 自己设置了范围就只认它自己的。A custom scope is all that counts.
        let custom = Game {
            path,
            engine: GameEngine::Ons.as_i32(),
            save_patterns: "envdata".to_owned(),
            ..Default::default()
        };
        assert_eq!(Scope::of(&custom).collect(&dir, false), ["envdata"]);

        // 吉里吉里的游戏目录里即使有 envdata 也不算存档。
        // In a KiriKiri game folder an envdata file is not a save.
        let kiri = Game {
            path: dir.to_string_lossy().into_owned(),
            engine: GameEngine::Kiri.as_i32(),
            ..Default::default()
        };
        assert_eq!(
            Scope::of(&kiri).collect(&dir, false),
            ["gloval.sav", "save0.dat", "save12.dat"]
        );
    }

    #[test]
    fn the_game_folder_is_the_path_or_its_parent() {
        let root = ScratchDir::new("sync-dir");
        fs::create_dir_all(root.join("game")).unwrap();
        assert_eq!(
            local_game_dir(root.join("game").to_str().unwrap()),
            Some(root.join("game"))
        );
        // .xp3 文件：取它所在的文件夹。
        // An .xp3 file: the folder holding it.
        let xp3 = root
            .join("game")
            .join("data.xp3")
            .to_string_lossy()
            .into_owned();
        assert_eq!(local_game_dir(&xp3), Some(root.join("game")));
        // 连斜杠都没有的路径无从判断。
        // A path without a single slash: nothing to go by.
        assert_eq!(local_game_dir("data.xp3"), None);
    }

    #[test]
    fn archives_are_packed_with_relative_names_and_restored() {
        let root = ScratchDir::new("sync-tar");
        let game = root.join("game");
        let dest = root.join("dest");
        fs::create_dir_all(&dest).unwrap();
        // 带空格和中文的文件名。File names with spaces and Chinese.
        for rel in ["savedata/save me.sav", "存档 1.dat"] {
            write(&game.join(rel), "payload");
            touch(&game.join(rel), 1_600_000_000);
        }
        fs::create_dir_all(game.join("savedata/空 目录")).unwrap();
        let entries = [
            "savedata",
            "savedata/save me.sav",
            "savedata/空 目录",
            "存档 1.dat",
        ];
        let entries: Vec<String> = entries.iter().map(|name| (*name).to_owned()).collect();

        let tar = root.join("saves.tar");
        tar_create(&game, &entries, &tar).unwrap();

        // 包里的条目恰好是清单上的那些，没有重复：tar 没有自己再把目录走一遍。
        // --quoting-style=literal 让 tar 原样输出文件名，不受语言环境影响。
        //
        // The archive holds exactly the listed entries, no duplicates: tar
        // did not walk the directories again. --quoting-style=literal makes
        // tar print the names as they are, whatever the locale.
        let listing = Command::new(TAR_PROGRAM)
            .args(["-tf", tar.to_str().unwrap(), "--quoting-style=literal"])
            .output()
            .unwrap();
        assert!(
            listing.status.success(),
            "{}",
            String::from_utf8_lossy(&listing.stderr)
        );
        let mut members: Vec<String> = String::from_utf8_lossy(&listing.stdout)
            .lines()
            .map(str::to_owned)
            .collect();
        members.sort();
        // tar 列目录条目时名字带尾斜杠。
        // tar prints directory members with a trailing slash.
        assert_eq!(
            members,
            [
                "savedata/",
                "savedata/save me.sav",
                "savedata/空 目录/",
                "存档 1.dat"
            ]
        );

        tar_extract(&tar, &dest).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("savedata/save me.sav")).unwrap(),
            "payload"
        );
        assert_eq!(
            fs::read_to_string(dest.join("存档 1.dat")).unwrap(),
            "payload"
        );
        // 空目录和修改时间都回来了。
        // The empty folder and the modification times come back.
        assert!(dest.join("savedata/空 目录").is_dir());
        assert_eq!(
            file_state(&dest.join("savedata/save me.sav")),
            Some((1_600_000_000, 7))
        );
    }

    #[test]
    fn tar_failures_explain_themselves() {
        let root = ScratchDir::new("sync-tar-errors");
        let game = root.join("game");
        fs::create_dir_all(&game).unwrap();
        let entries = vec!["nope.dat".to_owned()];

        // 清单里有不存在的文件：原因里带着 tar 自己的报错。
        // A listed file does not exist: the reason carries tar's complaint.
        let error = tar_create(&game, &entries, &root.join("out.tar")).unwrap_err();
        assert!(error.starts_with("tar exited with an error: "), "{error}");
        assert!(error.contains("nope.dat"), "{error}");

        // 打包程序不存在。There is no archiver.
        let error =
            tar_create_with("kr2-no-such-tar", &game, &entries, &root.join("out.tar")).unwrap_err();
        assert!(error.starts_with("spawn tar: "), "{error}");

        // 解一个不存在的包。Extracting an archive that is not there.
        let error = tar_extract(&root.join("missing.tar"), &game).unwrap_err();
        assert!(error.starts_with("tar exited with an error: "), "{error}");
    }

    #[test]
    fn the_sync_log_gets_one_entry_per_sync() {
        let root = ScratchDir::new("sync-log");
        let path = root.join("kirisame/sync.log");
        let game = Game {
            id: 7,
            name: "沙耶之歌".to_owned(),
            ..Default::default()
        };
        // 目录还不存在时写不进去。Nothing can be written before the folder
        // exists.
        assert!(
            append_sync_log(&path, &game, Direction::Upload, &SyncOutcome::failed("x")).is_err()
        );
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        let ok = SyncOutcome {
            ok: true,
            transferred: 3,
            log: SyncLog {
                messages: vec![
                    "packed 3 file(s) and 2 folder(s) into saves.tar (4 KiB)".to_owned(),
                ],
            },
        };
        append_sync_log(&path, &game, Direction::Upload, &ok).unwrap();
        let failed = SyncOutcome {
            ok: false,
            transferred: 0,
            log: SyncLog {
                messages: vec![
                    "download saves.tar: GET x: HTTP 404 (nothing uploaded yet?)".to_owned(),
                ],
            },
        };
        append_sync_log(&path, &game, Direction::Download, &failed).unwrap();

        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{text}");
        // 每条记录以本地时间戳开头，长 21 个字符：[2026-12-13 12:34:56]。
        // Each entry starts with a local timestamp, 21 characters long:
        // [2026-12-13 12:34:56].
        for line in [&lines[0], &lines[2]] {
            let stamp: Vec<char> = line.chars().take(21).collect();
            let digits = |indexes: &[usize]| indexes.iter().all(|i| stamp[*i].is_ascii_digit());
            assert_eq!(
                (
                    stamp[0], stamp[5], stamp[8], stamp[11], stamp[14], stamp[17], stamp[20]
                ),
                ('[', '-', '-', ' ', ':', ':', ']')
            );
            assert!(
                digits(&[1, 2, 3, 4, 6, 7, 9, 10, 12, 13, 15, 16, 18, 19]),
                "{line}"
            );
        }
        assert_eq!(
            &lines[0][21..],
            " upload game #7 (沙耶之歌) -> ok, 3 file(s)"
        );
        assert_eq!(
            lines[1],
            "  packed 3 file(s) and 2 folder(s) into saves.tar (4 KiB)"
        );
        assert_eq!(&lines[2][21..], " download game #7 (沙耶之歌) -> FAILED");
        assert_eq!(
            lines[3],
            "  download saves.tar: GET x: HTTP 404 (nothing uploaded yet?)"
        );
    }

    #[test]
    fn the_remote_folder_follows_the_vndb_id() {
        let root = ScratchDir::new("sync-remote-dir");
        let service = new_service(None, "kirisame-saves", &root);
        let matched = Game {
            id: 12,
            vndb_id: "v17".to_owned(),
            ..Default::default()
        };
        assert_eq!(service.remote_dir(&matched), "kirisame-saves/v17");
        // 没有匹配的游戏用 g 加编号。An unmatched game uses g plus its id.
        assert_eq!(
            service.remote_dir(&Game {
                id: 12,
                ..Default::default()
            }),
            "kirisame-saves/g12"
        );
        // TouchGal 的编号原样使用。A TouchGal id is used as is.
        let touchgal = Game {
            id: 12,
            vndb_id: "tg:abc".to_owned(),
            ..Default::default()
        };
        assert_eq!(service.remote_dir(&touchgal), "kirisame-saves/tg:abc");
    }

    #[test]
    fn local_saves_can_be_deleted() {
        let root = ScratchDir::new("sync-delete-local");
        let (dir, game) = fake_game(&root, 1, "");
        let outcome = delete_local_saves(&game);
        assert_eq!(
            outcome,
            SyncOutcome {
                ok: true,
                transferred: 4,
                log: SyncLog {
                    messages: vec![
                        "deleted Config/config.ini".to_owned(),
                        "deleted save2.sav".to_owned(),
                        "deleted savedata/nested/deep.sav".to_owned(),
                        "deleted savedata/save1.dat".to_owned(),
                    ]
                }
            }
        );
        assert!(dir.join("readme.txt").is_file());
        assert!(!dir.join("save2.sav").exists());
        // 再删一次：范围内已经没有东西。Deleting again: the scope is empty.
        assert_eq!(
            delete_local_saves(&game),
            SyncOutcome {
                ok: true,
                transferred: 0,
                log: SyncLog {
                    messages: vec!["no save files in scope".to_owned()]
                }
            }
        );
    }

    // ---- the networked part, against a canned server ----------------------

    #[test]
    fn uploads_create_the_folder_then_put_the_archive() {
        let root = ScratchDir::new("sync-upload");
        let db = db::Database::open_in_memory().unwrap();
        let (_, game) = fake_game(&root, 1, "v99999");
        let server = folder_ready_then(&[204]);
        let sleeps = Arc::new(Mutex::new(Vec::new()));
        let service = new_service(
            Some(WebDavClient::new(&server.url, "", "")),
            "kirisame-e2e",
            &root,
        )
        .with_sleep(recording_sleep(&sleeps));

        let outcome = service.sync(&db, &game, Direction::Upload);
        assert!(outcome.ok, "{outcome:?}");
        assert_eq!(outcome.transferred, 4);
        let archive_bytes = server.requests()[3].body.len();
        assert_eq!(
            outcome.log.messages,
            [format!(
                "packed 4 file(s) and {} folder(s) into {ARCHIVE_NAME} ({} KiB)",
                4,
                archive_bytes / 1024
            )]
        );
        assert!(sleeps.lock().unwrap().is_empty(), "nothing to retry");

        // 请求的顺序：两级 MKCOL，一次刷新，一次上传。
        // The order of the requests: two MKCOLs, one refresh, one upload.
        let requests = server.requests();
        let sequence: Vec<(&str, &str)> = requests
            .iter()
            .map(|request| (request.method.as_str(), request.path.as_str()))
            .collect();
        assert_eq!(
            sequence,
            [
                ("MKCOL", "/kirisame-e2e"),
                ("MKCOL", "/kirisame-e2e/v99999"),
                ("PROPFIND", "/kirisame-e2e/v99999"),
                ("PUT", "/kirisame-e2e/v99999/saves.tar"),
            ]
        );
        assert_eq!(requests[2].header("Refresh"), Some("true"));
        assert_eq!(requests[2].header("Depth"), Some("0"));
        assert_eq!(
            requests[3].header("Content-Type"),
            Some("application/octet-stream")
        );

        // 记账：一条 saves.tar 记录，大小等于压缩包。
        // Bookkeeping: one saves.tar record whose size is the archive's.
        let entry = db
            .archive_entry(game.id)
            .unwrap()
            .expect("the sync is recorded");
        assert_eq!(entry.rel_path, ARCHIVE_NAME);
        assert_eq!(entry.size, archive_bytes as i64);
        assert!(entry.local_mtime > 0);
        // 临时压缩包用完就删。The temporary archive is removed afterwards.
        assert!(!root.join("sync-tmp/game-1.tar").exists());
    }

    #[test]
    fn a_409_is_retried_with_backoff() {
        let root = ScratchDir::new("sync-409");
        let db = db::Database::open_in_memory().unwrap();
        let (_, game) = fake_game(&root, 1, "v99999");
        let server = folder_ready_then(&[409, 409, 204]);
        let sleeps = Arc::new(Mutex::new(Vec::new()));
        let service = new_service(
            Some(WebDavClient::new(&server.url, "", "")),
            "kirisame-e2e",
            &root,
        )
        .with_sleep(recording_sleep(&sleeps));
        let outcome = service.sync(&db, &game, Direction::Upload);
        assert!(outcome.ok, "{outcome:?}");
        assert_eq!(
            *sleeps.lock().unwrap(),
            [Duration::from_secs(2), Duration::from_secs(4)]
        );
        assert_eq!(puts(&server), 3);
    }

    #[test]
    fn a_persistent_409_fails_after_three_retries() {
        let root = ScratchDir::new("sync-409-fail");
        let db = db::Database::open_in_memory().unwrap();
        let (_, game) = fake_game(&root, 1, "v99999");
        let server = folder_ready_then(&[409, 409, 409, 409]);
        let sleeps = Arc::new(Mutex::new(Vec::new()));
        let service = new_service(
            Some(WebDavClient::new(&server.url, "", "")),
            "kirisame-e2e",
            &root,
        )
        .with_sleep(recording_sleep(&sleeps));
        let outcome = service.sync(&db, &game, Direction::Upload);
        assert!(!outcome.ok);
        assert_eq!(
            *sleeps.lock().unwrap(),
            [
                Duration::from_secs(2),
                Duration::from_secs(4),
                Duration::from_secs(6)
            ]
        );
        assert_eq!(puts(&server), 4, "the first try and three retries");
        assert_eq!(
            outcome.log.messages,
            ["upload saves.tar: PUT kirisame-e2e/v99999/saves.tar: HTTP 409"]
        );
        // 失败了就不记账，临时压缩包也删掉。
        // Nothing is recorded on failure, and the temporary archive is
        // removed.
        assert_eq!(db.archive_entry(game.id).unwrap(), None);
        assert!(!root.join("sync-tmp/game-1.tar").exists());
    }

    #[test]
    fn other_upload_errors_are_not_retried() {
        let root = ScratchDir::new("sync-500");
        let db = db::Database::open_in_memory().unwrap();
        let (_, game) = fake_game(&root, 1, "");
        // 路径里恰好有 409 这几个数字，不能因此被当成冲突。
        // The path happens to contain the digits 409; that must not make it
        // a conflict.
        let game = Game {
            vndb_id: "v4091".to_owned(),
            ..game
        };
        let server = folder_ready_then(&[500]);
        let sleeps = Arc::new(Mutex::new(Vec::new()));
        let service = new_service(
            Some(WebDavClient::new(&server.url, "", "")),
            "kirisame-e2e",
            &root,
        )
        .with_sleep(recording_sleep(&sleeps));
        let outcome = service.sync(&db, &game, Direction::Upload);
        assert!(!outcome.ok);
        assert!(sleeps.lock().unwrap().is_empty(), "a 500 is not retried");
        assert_eq!(puts(&server), 1);
        assert_eq!(
            outcome.log.messages,
            ["upload saves.tar: PUT kirisame-e2e/v4091/saves.tar: HTTP 500"]
        );
    }

    #[test]
    fn a_folder_that_cannot_be_created_stops_the_upload() {
        let root = ScratchDir::new("sync-mkcol");
        let db = db::Database::open_in_memory().unwrap();
        let (_, game) = fake_game(&root, 1, "v99999");
        // MKCOL 两次都 403（先不带斜杠，再带斜杠重试一次）。
        // MKCOL answers 403 both times (without the trailing slash, then
        // once more with it).
        let server = CannedServer::start(vec![
            Reply::status(403, "Forbidden"),
            Reply::status(403, "Forbidden"),
            Reply::status(204, "No Content"),
        ]);
        let service = new_service(
            Some(WebDavClient::new(&server.url, "", "")),
            "kirisame-e2e",
            &root,
        );
        let outcome = service.sync(&db, &game, Direction::Upload);
        assert!(!outcome.ok);
        assert_eq!(
            outcome.log.messages,
            ["cannot create remote folder kirisame-e2e/v99999: MKCOL kirisame-e2e: HTTP 403"]
        );
        assert_eq!(puts(&server), 0, "nothing is uploaded without the folder");
    }

    #[test]
    fn games_without_saves_upload_nothing() {
        let root = ScratchDir::new("sync-empty");
        let db = db::Database::open_in_memory().unwrap();
        let game = Game {
            id: 3,
            path: root.join("empty-game").to_string_lossy().into_owned(),
            ..Default::default()
        };
        fs::create_dir_all(&game.path).unwrap();
        let server = CannedServer::start(vec![]);
        let service = new_service(
            Some(WebDavClient::new(&server.url, "", "")),
            "kirisame-e2e",
            &root,
        );
        assert_eq!(
            service.sync(&db, &game, Direction::Upload),
            SyncOutcome {
                ok: true,
                transferred: 0,
                log: SyncLog {
                    messages: vec!["no save files found in scope".to_owned()]
                }
            }
        );
        assert!(server.requests().is_empty(), "no network round trip");
    }

    #[test]
    fn downloads_restore_the_archive_and_warn_about_conflicts() {
        let root = ScratchDir::new("sync-download");
        let db = db::Database::open_in_memory().unwrap();
        let (dir, game) = fake_game(&root, 1, "v99999");

        // 云端那一份：用现在完好的存档打一个包。
        // The copy in the cloud: an archive of the saves as they are now.
        let archive = root.join("cloud.tar");
        let scope = Scope::of(&game);
        tar_create(&dir, &scope.collect(&dir, true), &archive).unwrap();
        let archive_bytes = fs::metadata(&archive).unwrap().len() as i64;
        // 上次同步记录的时间很早。The last sync is recorded long ago.
        db.replace_with_archive_entry(
            game.id,
            &SyncEntry {
                rel_path: ARCHIVE_NAME.to_owned(),
                local_mtime: 1_600_000_000,
                remote_mtime: 1_600_000_000,
                size: archive_bytes,
            },
        )
        .unwrap();

        // 本地丢了大半存档，只剩一个改动过的。
        // Most local saves are lost; one changed one is left.
        fs::remove_dir_all(dir.join("savedata")).unwrap();
        fs::remove_dir_all(dir.join("Config")).unwrap();
        write(&dir.join("save2.sav"), "changed since the last sync");

        let down = CannedServer::start(vec![Reply::ok(fs::read(&archive).unwrap())]);
        let service = new_service(
            Some(WebDavClient::new(&down.url, "", "")),
            "kirisame-e2e",
            &root,
        );
        let outcome = service.sync(&db, &game, Direction::Download);
        assert!(outcome.ok, "{outcome:?}");
        assert_eq!(outcome.transferred, 4);
        assert_eq!(outcome.log.messages, [CONFLICT]);
        assert_eq!(down.requests()[0].path, "/kirisame-e2e/v99999/saves.tar");

        assert_eq!(
            fs::read_to_string(dir.join("savedata/save1.dat")).unwrap(),
            "save-one-payload"
        );
        assert_eq!(
            fs::read_to_string(dir.join("savedata/nested/deep.sav")).unwrap(),
            "nested-save"
        );
        assert_eq!(
            fs::read_to_string(dir.join("save2.sav")).unwrap(),
            "save-two-payload"
        );
        assert_eq!(
            fs::read_to_string(dir.join("Config/config.ini")).unwrap(),
            "[game]\nvolume=7\n"
        );
        // 空文件夹也恢复了；不在范围内的文件原样不动。
        // The empty folder is back too; the file out of scope is untouched.
        assert!(dir.join("savedata/empty").is_dir());
        assert_eq!(
            fs::read_to_string(dir.join("readme.txt")).unwrap(),
            "not a save"
        );
        // 记录换成了新压缩包的大小。The record now carries the archive's size.
        let recorded = db.archive_entry(game.id).unwrap().unwrap();
        assert_eq!(recorded.size, archive_bytes);
        assert!(recorded.local_mtime > 0 && recorded.local_mtime == recorded.remote_mtime);

        // 再下载一次：恢复回来的文件带着压缩包里原来的时间，不比上次同步新，不再
        // 提示冲突。
        //
        // Downloading again: the restored files carry their original times
        // from the archive, nothing is newer than the last sync, and no
        // conflict is reported.
        let again = CannedServer::start(vec![Reply::ok(fs::read(&archive).unwrap())]);
        let service = new_service(
            Some(WebDavClient::new(&again.url, "", "")),
            "kirisame-e2e",
            &root,
        );
        let outcome = service.sync(&db, &game, Direction::Download);
        assert!(outcome.ok, "{outcome:?}");
        assert!(
            outcome.log.messages.is_empty(),
            "{:?}",
            outcome.log.messages
        );
        assert!(!root.join("sync-tmp/game-1.tar").exists());
    }

    #[test]
    fn a_missing_remote_archive_is_reported() {
        let root = ScratchDir::new("sync-missing");
        let db = db::Database::open_in_memory().unwrap();
        let (_, game) = fake_game(&root, 1, "v99999");
        let server = CannedServer::start(vec![Reply::status(404, "Not Found")]);
        let service = new_service(
            Some(WebDavClient::new(&server.url, "", "")),
            "kirisame-e2e",
            &root,
        );
        let outcome = service.sync(&db, &game, Direction::Download);
        assert!(!outcome.ok);
        assert_eq!(
            outcome.log.messages,
            [
                "download saves.tar: GET kirisame-e2e/v99999/saves.tar: HTTP 404 (nothing uploaded yet?)"
            ]
        );
        assert_eq!(db.archive_entry(game.id).unwrap(), None);
    }

    #[test]
    fn without_webdav_nothing_is_synced() {
        let root = ScratchDir::new("sync-unconfigured");
        let db = db::Database::open_in_memory().unwrap();
        let (_, game) = fake_game(&root, 1, "v99999");
        let service = new_service(None, "kirisame-saves", &root);
        let unconfigured = ["WebDAV is not configured".to_owned()];
        for direction in [Direction::Upload, Direction::Download] {
            let outcome = service.sync(&db, &game, direction);
            assert!(!outcome.ok);
            assert_eq!(outcome.log.messages, unconfigured);
        }
        let outcome = service.delete_remote_saves(&game);
        assert!(!outcome.ok);
        assert_eq!(outcome.log.messages, unconfigured);
    }

    #[test]
    fn remote_saves_can_be_deleted_even_if_they_never_existed() {
        let root = ScratchDir::new("sync-delete-remote");
        let game = Game {
            id: 5,
            vndb_id: "v17".to_owned(),
            ..Default::default()
        };
        // 已经不在了（404）也算成功。Gone already (404) counts as success.
        let gone = CannedServer::start(vec![Reply::status(404, "Not Found")]);
        let service = new_service(
            Some(WebDavClient::new(&gone.url, "", "")),
            "kirisame-saves",
            &root,
        );
        assert_eq!(
            service.delete_remote_saves(&game),
            SyncOutcome {
                ok: true,
                transferred: 0,
                log: SyncLog {
                    messages: vec!["deleted kirisame-saves/v17/saves.tar".to_owned()]
                }
            }
        );
        assert_eq!(gone.requests()[0].method, "DELETE");

        // 真的删不掉时报告原因。When it really cannot be deleted, say why.
        let denied = CannedServer::start(vec![Reply::status(507, "Insufficient Storage")]);
        let service = new_service(
            Some(WebDavClient::new(&denied.url, "", "")),
            "kirisame-saves",
            &root,
        );
        assert_eq!(
            service.delete_remote_saves(&game),
            SyncOutcome::failed("DELETE kirisame-saves/v17/saves.tar: HTTP 507")
        );
    }

    #[test]
    fn settings_fill_in_the_connection() {
        let db = db::Database::open_in_memory().unwrap();
        // 没填地址：服务存在，但不带连接。
        // No address: the service exists but has no connection.
        assert!(SyncService::from_settings(&db).dav.is_none());

        let server = CannedServer::start(vec![
            Reply::status(207, "Multi-Status").with_body("<D:multistatus xmlns:D=\"DAV:\"/>"),
        ]);
        settings::set(&db, settings::keys::WEBDAV_URL, &format!("{}/", server.url)).unwrap();
        settings::set(&db, settings::keys::WEBDAV_USER, "alice").unwrap();
        settings::set(&db, settings::keys::WEBDAV_PASS, "secret").unwrap();
        settings::set(&db, settings::keys::WEBDAV_BASE, "my-saves").unwrap();
        let service = SyncService::from_settings(&db);
        assert_eq!(service.base, "my-saves");
        assert_eq!(service.tmp_dir, paths::sync_tmp_dir());
        // 地址、用户名和密码都接到了连接上。
        // The address, the user name and the password reached the connection.
        service
            .dav
            .as_ref()
            .unwrap()
            .list("")
            .expect("the listing succeeds");
        let request = &server.requests()[0];
        assert_eq!(request.path, "/");
        assert_eq!(
            request.header("Authorization"),
            Some("Basic YWxpY2U6c2VjcmV0")
        );
    }
}
