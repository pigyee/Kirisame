// SPDX-License-Identifier: AGPL-3.0-only
//! 查找并启动引擎的可执行文件。对应 C++ 版的 `GameLauncher.cpp`。
//!
//! 库前端自己不运行游戏，而是把引擎当作子进程启动。两种引擎的调用约定不同：
//!
//! | 引擎 | 可执行文件 | 参数 | 工作目录 |
//! | --- | --- | --- | --- |
//! | KiriKiri | `kirisame` | `<游戏路径> [--size=宽x高] [--fullscreen]` | 不变 |
//! | ONS | `onsyuri` | `-r <游戏路径> [--width 宽 --height 高] [--fullscreen]` | 游戏目录 |
//!
//! Finding and launching the engine executables; the counterpart of
//! `GameLauncher.cpp` in the C++ version.
//!
//! The library does not run games itself; it starts the engine as a
//! subprocess. The two engines have different calling conventions:
//!
//! | Engine | Executable | Arguments | Working directory |
//! | --- | --- | --- | --- |
//! | KiriKiri | `kirisame` | `<game path> [--size=WxH] [--fullscreen]` | unchanged |
//! | ONS | `onsyuri` | `-r <game path> [--width W --height H] [--fullscreen]` | the game folder |

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::model::GameEngine;

/// 播放器的候选文件名，新名字在前，旧名字在后，新旧版本混装时都能找到。
/// Candidate file names of the player: the current name first, then the
/// kirikinux names of older builds, so that a mixed installation still works.
const PLAYER_NAMES: [&str; 4] = ["kirisame2", "kirisame", "kirikinux2", "kirikinux"];

/// ONS 引擎的可执行文件名。File name of the ONS engine executable.
const ONSYURI_NAMES: [&str; 1] = ["onsyuri"];

/// 游戏目录里出现这些文件之一就按 ONS 引擎处理。
/// A game folder containing any of these files is treated as an ONS game.
const ONS_MARKERS: [&str; 6] = [
    "nscript.dat",
    "script.nss",
    "arc.nsa",
    "arc.sa",
    "arc.sar",
    "nscript.tjs",
];

/// 当前进程所在的可执行文件目录，取不到时为 `None`。
/// Directory of the running executable, or `None` when it cannot be told.
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// 文件是否存在且带有执行位。
///
/// GLib 的 `G_FILE_TEST_IS_EXECUTABLE` 实际调用 `access(path, X_OK)`，会考虑当前用户；
/// 这里只看权限位上的执行位，对这个用途足够：候选文件都是用户自己装的那几个。
///
/// Whether the file exists and has an executable bit.
///
/// GLib's `G_FILE_TEST_IS_EXECUTABLE` calls `access(path, X_OK)` and therefore
/// accounts for the current user; this only looks at the permission bits,
/// which is enough here: the candidates are the few executables the user
/// installed themselves.
fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|meta| !meta.is_dir() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// 在 `PATH` 里查找可执行文件。Searches `PATH` for an executable.
fn on_path(names: &[&str]) -> Option<PathBuf> {
    names.iter().find_map(glib::find_program_in_path)
}

/// 按"环境变量 → 可执行文件同目录 → `PATH`"的顺序查找。
///
/// `override_value` 是用户用来指定路径的环境变量；它非空却不可执行时直接被忽略，
/// 继续往后找（与 C++ 版一致）。
///
/// Looks the executable up in the order "environment variable → next to the
/// running executable → `PATH`".
///
/// `override_value` is the environment variable through which the user can
/// point at a path. A non-empty value that is not executable is ignored and
/// the search goes on (same as the C++ version).
fn locate(override_value: Option<&OsStr>, names: &[&str]) -> Option<PathBuf> {
    if let Some(value) = override_value.filter(|value| !value.is_empty()) {
        let candidate = PathBuf::from(value);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    let next_to_exe = || {
        exe_dir().and_then(|dir| {
            names
                .iter()
                .map(|name| dir.join(name))
                .find(|path| is_executable(path))
        })
    };
    next_to_exe().or_else(|| on_path(names))
}

/// 查找 KiriKiri 播放器：`$KIRISAME_PLAYER` → 与本程序同目录的 `kirisame` 等 → `PATH`。
/// 找不到时返回 `None`。
///
/// Locates the KiriKiri player: `$KIRISAME_PLAYER`, then `kirisame` and the
/// other names next to this executable, then `PATH`. `None` when nothing
/// usable is found.
pub fn find_player() -> Option<PathBuf> {
    locate(
        std::env::var_os("KIRISAME_PLAYER").as_deref(),
        &PLAYER_NAMES,
    )
}

/// 查找 ONS 引擎 `onsyuri`，顺序同上，环境变量是 `$KIRISAME_ONSYURI`。
/// Locates the ONS engine `onsyuri` in the same order; the environment
/// variable is `$KIRISAME_ONSYURI`.
pub fn find_onsyuri() -> Option<PathBuf> {
    locate(
        std::env::var_os("KIRISAME_ONSYURI").as_deref(),
        &ONSYURI_NAMES,
    )
}

/// 按游戏目录里的文件判断引擎：有 `nscript.dat`、`script.nss`、`arc.nsa` 等之一就是
/// ONS，其余（包括 `.xp3` 这类文件和打不开的路径）都按 KiriKiri 处理。
///
/// Tells the engine from the contents of the game folder: an ONS game when it
/// contains `nscript.dat`, `script.nss`, `arc.nsa` or one of the other
/// markers; KiriKiri for everything else, including files such as `.xp3` and
/// paths that cannot be opened.
pub fn detect_engine(game_path: &str) -> GameEngine {
    let path = Path::new(game_path);
    if !path.is_dir() {
        return GameEngine::Kiri;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return GameEngine::Kiri;
    };
    let is_ons = entries.flatten().any(|entry| {
        ONS_MARKERS
            .iter()
            .any(|marker| entry.file_name() == *marker)
    });
    if is_ons {
        GameEngine::Ons
    } else {
        GameEngine::Kiri
    }
}

/// 拼出启动引擎用的完整命令行（第一个元素是 `player` 本身）。
///
/// 宽或高不大于 0 时省略尺寸参数：KiriKiri 引擎要求 `--size` 同时带宽和高，ONS
/// 引擎的 `--width` / `--height` 则可以只给其中一个。
///
/// Builds the full command line for starting the engine (`player` is the
/// first element).
///
/// Size arguments are left out when the width or height is not positive:
/// the KiriKiri engine needs both values in `--size`, whereas the ONS engine
/// accepts `--width` / `--height` on their own.
pub fn build_argv(
    player: &Path,
    engine: GameEngine,
    game_path: &str,
    win_w: i32,
    win_h: i32,
    fullscreen: bool,
) -> Vec<String> {
    let mut argv = vec![player.to_string_lossy().into_owned()];
    match engine {
        GameEngine::Ons => {
            argv.push("-r".to_owned());
            argv.push(game_path.to_owned());
            if win_w > 0 {
                argv.extend(["--width".to_owned(), win_w.to_string()]);
            }
            if win_h > 0 {
                argv.extend(["--height".to_owned(), win_h.to_string()]);
            }
        }
        GameEngine::Kiri => {
            argv.push(game_path.to_owned());
            if win_w > 0 && win_h > 0 {
                argv.push(format!("--size={win_w}x{win_h}"));
            }
        }
    }
    if fullscreen {
        argv.push("--fullscreen".to_owned());
    }
    argv
}

/// 启动引擎并返回子进程句柄。子进程退出不会在这里被等待，调用方自己用
/// `Subprocess::wait_future()` 等它。
///
/// Starts the engine and returns the subprocess handle. The child is not
/// waited for here; the caller does that itself with
/// `Subprocess::wait_future()`.
///
/// # Errors
///
/// 进程拉不起来时返回 GLib 的错误信息。
/// Returns GLib's error message when the process cannot be spawned.
pub fn launch(
    player: &Path,
    engine: GameEngine,
    game_path: &str,
    win_w: i32,
    win_h: i32,
    fullscreen: bool,
) -> Result<gio::Subprocess, String> {
    let argv = build_argv(player, engine, game_path, win_w, win_h, fullscreen);
    let argv: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    let spawned = if engine == GameEngine::Ons {
        // ONS 游戏必须以游戏目录为工作目录：onsyuri 按 CWD 而不是按 -r 的根目录
        // 解析 default.ttf 和存档，找不到字体时 init() 会无声地以 255 退出。
        //
        // ONS games must run with the game folder as the working directory:
        // onsyuri resolves default.ttf and the save files relative to the CWD,
        // not to the -r root, and exits 255 from init() without a message when
        // the font is not found.
        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::NONE);
        launcher.set_cwd(game_path);
        launcher.spawn(&argv)
    } else {
        gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE)
    };
    spawned.map_err(|err| err.message().to_string())
}

/// 子进程是否还在运行。`None` 当作没在运行。
///
/// 只有在开始等待这个进程（`wait_async` / `wait_future`）之后结果才有意义：
/// GLib 在那之前一律报告"未退出"。
///
/// Whether the subprocess is still running; `None` counts as not running.
///
/// The answer is only meaningful once the process is being waited for
/// (`wait_async` / `wait_future`): before that GLib always reports "not
/// exited".
pub fn is_running(proc: Option<&gio::Subprocess>) -> bool {
    proc.is_some_and(|proc| !proc.has_exited() && !proc.has_signaled())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    fn argv(
        player: &str,
        engine: GameEngine,
        game: &str,
        w: i32,
        h: i32,
        fullscreen: bool,
    ) -> Vec<String> {
        build_argv(Path::new(player), engine, game, w, h, fullscreen)
    }

    #[test]
    fn kirikiri_command_line() {
        assert_eq!(
            argv(
                "/bin/kirisame",
                GameEngine::Kiri,
                "/games/saya",
                1280,
                720,
                false
            ),
            ["/bin/kirisame", "/games/saya", "--size=1280x720"],
        );
        assert_eq!(
            argv(
                "/bin/kirisame",
                GameEngine::Kiri,
                "/games/a.xp3",
                1920,
                1080,
                true
            ),
            [
                "/bin/kirisame",
                "/games/a.xp3",
                "--size=1920x1080",
                "--fullscreen"
            ],
        );
        // --size 需要宽和高同时有效，缺一个就整个省略。
        // --size needs a valid width and height; without both it is left out.
        assert_eq!(
            argv("/bin/kirisame", GameEngine::Kiri, "/g", 0, 720, false),
            ["/bin/kirisame", "/g"],
        );
        assert_eq!(
            argv("/bin/kirisame", GameEngine::Kiri, "/g", 1280, -1, false),
            ["/bin/kirisame", "/g"],
        );
    }

    #[test]
    fn ons_command_line() {
        assert_eq!(
            argv(
                "/bin/onsyuri",
                GameEngine::Ons,
                "/games/saya",
                1280,
                720,
                true
            ),
            [
                "/bin/onsyuri",
                "-r",
                "/games/saya",
                "--width",
                "1280",
                "--height",
                "720",
                "--fullscreen"
            ],
        );
        // 宽和高各自独立。Width and height are independent.
        assert_eq!(
            argv("/bin/onsyuri", GameEngine::Ons, "/g", 0, 720, false),
            ["/bin/onsyuri", "-r", "/g", "--height", "720"],
        );
        assert_eq!(
            argv("/bin/onsyuri", GameEngine::Ons, "/g", 0, 0, false),
            ["/bin/onsyuri", "-r", "/g"]
        );
    }

    #[test]
    fn engine_detection() {
        let root =
            std::env::temp_dir().join(format!("kirisame-launcher-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        // 空目录、打不开的路径、普通文件都按 KiriKiri 处理。
        // An empty folder, a missing path and a plain file are all KiriKiri.
        let kiri = root.join("kiri");
        std::fs::create_dir(&kiri).unwrap();
        std::fs::write(kiri.join("data.xp3"), b"").unwrap();
        assert_eq!(detect_engine(kiri.to_str().unwrap()), GameEngine::Kiri);
        assert_eq!(
            detect_engine(root.join("missing").to_str().unwrap()),
            GameEngine::Kiri
        );
        assert_eq!(
            detect_engine(kiri.join("data.xp3").to_str().unwrap()),
            GameEngine::Kiri
        );

        for marker in ONS_MARKERS {
            let ons = root.join(format!("ons-{}", marker.replace('.', "-")));
            std::fs::create_dir(&ons).unwrap();
            assert_eq!(
                detect_engine(ons.to_str().unwrap()),
                GameEngine::Kiri,
                "empty {marker}"
            );
            std::fs::write(ons.join(marker), b"").unwrap();
            assert_eq!(
                detect_engine(ons.to_str().unwrap()),
                GameEngine::Ons,
                "with {marker}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn executable_detection() {
        let root = std::env::temp_dir().join(format!("kirisame-exec-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let script = root.join("tool.sh");
        std::fs::write(&script, b"#!/bin/sh\n").unwrap();
        assert!(!is_executable(&script));
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_executable(&script));
        // 目录即使有执行位也不算可执行文件。
        // A directory does not count as an executable, whatever its mode.
        assert!(!is_executable(&root));
        assert!(!is_executable(&root.join("missing")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_environment_override_wins() {
        let root =
            std::env::temp_dir().join(format!("kirisame-override-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let script = root.join("my-player");
        std::fs::write(&script, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let value: OsString = script.clone().into_os_string();

        assert_eq!(locate(Some(&value), &["kirisame"]), Some(script.clone()));
        // 空值或不可执行的值被忽略，继续按默认顺序查找。
        // An empty or non-executable value is ignored and the default search
        // goes on.
        assert_eq!(
            locate(Some(OsStr::new("")), &["definitely-not-a-program"]),
            None
        );
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(locate(Some(&value), &["definitely-not-a-program"]), None);
        assert_eq!(locate(None, &["definitely-not-a-program"]), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
