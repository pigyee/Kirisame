// SPDX-License-Identifier: AGPL-3.0-only
//! 应用数据在磁盘上的位置。
//!
//! 全部位于 `$XDG_DATA_HOME/kirisame/` 之下（没有设置 `XDG_DATA_HOME` 时是
//! `~/.local/share/kirisame/`）。引擎自己也用这个目录存放崩溃报告，库前端在它下面
//! 再分出一个 `library/`。路径与 C++ 版完全一致，两个实现读写同一份数据。
//!
//! Where the application keeps its data on disk.
//!
//! Everything lives under `$XDG_DATA_HOME/kirisame/` (`~/.local/share/kirisame/`
//! when `XDG_DATA_HOME` is unset). The engine itself uses this directory for
//! crash reports; the library front end adds a `library/` subdirectory below
//! it. The paths are the same as in the C++ version, so both implementations
//! work on the same data.

use std::io;
use std::path::{Path, PathBuf};

/// 数据根目录 `…/kirisame/`。
/// Data root, `…/kirisame/`.
pub fn base_dir() -> PathBuf {
    glib::user_data_dir().join("kirisame")
}

/// 库前端的数据目录 `…/kirisame/library/`，数据库和封面缓存都在里面。
/// Data directory of the library, `…/kirisame/library/`; holds the database
/// and the cover cache.
pub fn data_dir() -> PathBuf {
    base_dir().join("library")
}

/// 数据库文件 `…/kirisame/library/library.db`。
/// The database file, `…/kirisame/library/library.db`.
pub fn database_path() -> PathBuf {
    data_dir().join("library.db")
}

/// 封面缓存目录 `…/kirisame/library/covers/`。
/// The cover cache directory, `…/kirisame/library/covers/`.
pub fn covers_dir() -> PathBuf {
    data_dir().join("covers")
}

/// 存档同步的日志 `…/kirisame/sync.log`。
///
/// C++ 版有个不一致：同步时写的是这个文件，"查看日志"按钮打开的却是改名前的
/// `…/kirikinux/sync.log`，于是点开一个空文件。这里读写都用同一个路径。
///
/// The save-sync log, `…/kirisame/sync.log`.
///
/// The C++ version is inconsistent here: syncing writes this file, but the
/// "view log" button opens the pre-rename `…/kirikinux/sync.log` and therefore
/// shows an empty file. Both use the same path here.
pub fn sync_log_path() -> PathBuf {
    base_dir().join("sync.log")
}

/// 存档打包、解包时使用的临时目录 `…/kirisame/sync-tmp/`。
/// Scratch directory used while packing or unpacking saves,
/// `…/kirisame/sync-tmp/`.
pub fn sync_tmp_dir() -> PathBuf {
    base_dir().join("sync-tmp")
}

/// 确保数据目录存在并返回它，启动时调用一次。
///
/// 如果改名前的 `…/kirikinux/library/` 还在而新目录还不存在，会把它整个搬到新位置；
/// 搬不动（例如没有权限）不影响启动，旧目录保持原样。
///
/// Makes sure the data directory exists and returns it; called once at startup.
///
/// If the pre-rename `…/kirikinux/library/` still exists and the new directory
/// does not, it is moved to the new location as a whole. When the move fails
/// (no permission, say) startup continues and the old directory is left alone.
pub fn prepare_data_dir() -> io::Result<PathBuf> {
    prepare_data_dir_in(&glib::user_data_dir())
}

/// [`prepare_data_dir`] 的可测试版本：`xdg_data_home` 是 XDG 数据目录本身
/// （即 `$XDG_DATA_HOME` 的取值）。
///
/// Testable form of [`prepare_data_dir`]: `xdg_data_home` is the XDG data
/// directory itself (the value of `$XDG_DATA_HOME`).
pub fn prepare_data_dir_in(xdg_data_home: &Path) -> io::Result<PathBuf> {
    let data = xdg_data_home.join("kirisame").join("library");
    let legacy = xdg_data_home.join("kirikinux").join("library");
    if legacy.is_dir() && !data.exists() {
        create_private_dir(data.parent().expect("data dir has a parent"))?;
        // 目标已存在时 rename 会失败，上面已经确认过它不存在；其它失败不致命。
        // rename fails when the target exists, which was ruled out above;
        // other failures are not fatal.
        let _ = std::fs::rename(&legacy, &data);
    }
    create_private_dir(&data)?;
    Ok(data)
}

/// 递归创建目录，权限 0700（受 umask 影响），与 C++ 版的
/// `g_mkdir_with_parents(…, 0700)` 一致：目录已经存在时按成功返回，路径中间挡着
/// 同名文件时才报错。封面缓存（`cover.rs`）和存档同步（`sync.rs`）也用它。
///
/// Creates a directory and its parents with mode 0700 (subject to the umask),
/// like `g_mkdir_with_parents(…, 0700)` in the C++ version: an existing
/// directory counts as success, and only a file in the way is an error. The
/// cover cache (`cover.rs`) and the save sync (`sync.rs`) use it too.
pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个测试独占的临时根目录，测试结束自动删除。
    /// A temporary root directory owned by one test, removed when it ends.
    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("kirisame-paths-test-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_the_data_directory() {
        let root = TempRoot::new("create");
        let data = prepare_data_dir_in(&root.0).unwrap();
        assert_eq!(data, root.0.join("kirisame").join("library"));
        assert!(data.is_dir());
    }

    #[test]
    fn moves_the_pre_rename_directory_once() {
        let root = TempRoot::new("legacy");
        let old = root.0.join("kirikinux").join("library");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("library.db"), b"old database").unwrap();

        let data = prepare_data_dir_in(&root.0).unwrap();
        // 旧库整个搬到了新目录，旧位置不再存在。
        // The old library moved as a whole; the old location is gone.
        assert_eq!(
            std::fs::read(data.join("library.db")).unwrap(),
            b"old database"
        );
        assert!(!old.exists());

        // 新目录已经有了之后，即使旧目录再出现也不会被覆盖。
        // Once the new directory exists, a reappearing old one is not moved
        // over it.
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("library.db"), b"later").unwrap();
        prepare_data_dir_in(&root.0).unwrap();
        assert_eq!(
            std::fs::read(data.join("library.db")).unwrap(),
            b"old database"
        );
    }

    #[test]
    fn ignores_a_legacy_file_with_the_wrong_type() {
        // `kirikinux/library` 是普通文件而不是目录时保持不动。
        // A plain file called `kirikinux/library` is left untouched.
        let root = TempRoot::new("not-a-dir");
        std::fs::create_dir_all(root.0.join("kirikinux")).unwrap();
        std::fs::write(root.0.join("kirikinux").join("library"), b"").unwrap();
        let data = prepare_data_dir_in(&root.0).unwrap();
        assert!(data.is_dir());
        assert!(root.0.join("kirikinux").join("library").is_file());
    }
}
