// SPDX-License-Identifier: AGPL-3.0-only
//! 添加游戏和批量导入时在文件系统上做的事：
//!
//! - [`title_from_path`]：从一个路径猜出标题，作为搜索元数据的关键词；
//! - [`is_game_file`]、[`looks_like_game`]：一个文件或目录算不算游戏；
//! - [`scan`]：在一个目录里找出所有游戏，最多往下看两层。
//!
//! 这里不碰界面，也不碰数据库，所以可以直接做单元测试。
//!
//! What happens on the file system when a game is added or a folder is
//! imported in bulk:
//!
//! - [`title_from_path`]: guesses a title from a path, the first search term
//!   for the metadata;
//! - [`is_game_file`], [`looks_like_game`]: whether a file or a directory
//!   counts as a game;
//! - [`scan`]: finds every game below a directory, looking two levels deep.
//!
//! Nothing here touches the UI or the database, so it is directly unit
//! testable.

use std::path::{Path, PathBuf};

/// XP3 包里常见的内容名。游戏目录里的 `data.xp3`、`patch.xp3` 之类只说明里面装的是
/// 什么，不能当标题用，这时标题取上一级目录的名字。
///
/// Names of what XP3 archives usually hold. A `data.xp3` or `patch.xp3` in a
/// game folder only says what is inside, not what the game is called, so the
/// title is taken from the folder above.
const GENERIC_FILE_NAMES: [&str; 19] = [
    "data", "patch", "voice", "bgm", "bg", "ev", "chip", "sound", "se", "fg", "chara", "face",
    "sysdata", "ini", "script", "krkr", "engine", "thr", "graph",
];

/// 游戏目录里出现其中任何一个文件，就按游戏目录处理：KiriKiri 的启动脚本，或者
/// ONS 引擎的脚本和归档。与 `launcher::detect_engine` 认的是同一批 ONS 文件。
///
/// A directory holding any of these files counts as a game folder: the start
/// script of KiriKiri, or the scripts and archives of the ONS engine. The ONS
/// files are the ones `launcher::detect_engine` knows too.
const GAME_MARKERS: [&str; 7] = [
    "startup.tjs",
    "nscript.dat",
    "script.nss",
    "arc.nsa",
    "arc.sa",
    "arc.sar",
    "nscript.tjs",
];

/// 把文件名 `name` 开头的几段方括号内容去掉，比如 `[221222][nitroplus]沙耶の唄` 得到
/// `沙耶の唄`。日文游戏的目录名习惯把发售日和厂商放在开头的方括号里，搜索时带着它们
/// 反而搜不到。
///
/// Drops the bracketed groups at the start of the file `name`, so that
/// `[221222][nitroplus]沙耶の唄` gives `沙耶の唄`. Japanese game folders
/// commonly put the release date and the company into leading brackets, and a
/// search with them in finds nothing.
fn strip_leading_brackets(mut name: &str) -> &str {
    loop {
        let rest = name.trim_start();
        if let Some(after) = rest.strip_prefix('[')
            && let Some(end) = after.find(']')
            && !after[..end].is_empty()
        {
            name = &after[end + 1..];
            continue;
        }
        return rest;
    }
}

/// 从一个游戏目录或 XP3 文件的路径猜出标题：
///
/// - 取文件名本身（去掉 `.xp3` 扩展名）；
/// - 文件名是 `data`、`patch` 这类通用的内容名时，改取上一级目录的名字；
/// - 去掉开头的几段方括号内容和首尾空白。
///
/// 得到的只是搜索元数据的起点，库里最后的名称以用户选定的条目为准。
///
/// Guesses a title from the path of a game folder or XP3 file:
///
/// - the file name itself (without the `.xp3` extension);
/// - a generic content name such as `data` or `patch` gives the name of the
///   folder above instead;
/// - leading bracketed groups and surrounding blanks are dropped.
///
/// The result is only the starting point of the metadata search; the name
/// kept in the library is the one of the entry the user picks.
pub fn title_from_path(path: &str) -> String {
    let path = Path::new(path);
    let mut name = file_stem(path);
    if has_xp3_extension(path)
        && GENERIC_FILE_NAMES.contains(&name.to_ascii_lowercase().as_str())
        && let Some(parent) = path.parent().map(file_name)
    {
        name = parent;
    }
    strip_leading_brackets(name).trim().to_owned()
}

/// 路径最后一段去掉扩展名之后的名字（按字符串取，路径不一定存在）；取不到时是空串。
///
/// The last element of the path without its extension, as text (the path need
/// not exist); an empty string when there is none.
fn file_stem(path: &Path) -> &str {
    path.file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("")
}

/// 路径最后一段的文件名（按字符串取，路径不一定存在）；取不到时是空串。
///
/// The last element of the path as text (the path need not exist); an empty
/// string when there is none.
fn file_name(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
}

/// 扩展名是不是 `.xp3`（不分大小写）。
///
/// Whether the extension is `.xp3` (regardless of case).
fn has_xp3_extension(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("xp3"))
}

/// 这个文件是不是 XP3 包：是一个文件，而且扩展名是 `.xp3`。只看扩展名，不看内容。
///
/// Whether the file is an XP3 archive: a file whose extension is `.xp3`. By
/// extension only, not by content.
pub fn is_game_file(path: &Path) -> bool {
    path.is_file() && has_xp3_extension(path)
}

/// 这个目录看起来是不是一个游戏：里面有 XP3 包，或者有启动脚本、ONS 引擎的文件之一。
/// 打不开目录时按"不是"处理。
///
/// Whether the directory looks like a game: it holds an XP3 archive, a start
/// script or one of the ONS engine files. A directory that cannot be read is
/// taken for "no".
pub fn looks_like_game(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|name| GAME_MARKERS.contains(&name))
            || is_game_file(&entry.path())
    })
}

/// 读出一个目录的子项，按名字排序（不分大小写）；打不开目录时得到空表。
///
/// The children of a directory sorted by name (case-insensitively); an empty
/// list when it cannot be read.
fn sorted_children(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut children: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    children.sort_by_key(|child| {
        child
            .file_name()
            .map(|name| name.to_string_lossy().into_owned().to_lowercase())
            .unwrap_or_default()
    });
    children
}

/// 在 `root` 里找出游戏，按名字排序：
///
/// - `root` 里的每个 XP3 文件；
/// - `root` 里每个像游戏的子目录；
/// - 再往下一层：不像游戏的子目录只是分类用的文件夹，它里面的 XP3 文件和游戏目录也算。
///
/// 只看两层，免得在一个装了很多东西的目录上走太久。
///
/// Finds the games in `root`, sorted by name:
///
/// - every XP3 file directly in `root`;
/// - every child directory of `root` that looks like a game;
/// - one level further down: a child directory that is no game is only a
///   folder for sorting, so the XP3 files and game folders inside it count.
///
/// Only two levels are looked at, so that a directory with a lot in it is not
/// walked for long.
pub fn scan(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in sorted_children(root) {
        if is_game_file(&entry) {
            found.push(entry);
        } else if entry.is_dir() {
            if looks_like_game(&entry) {
                found.push(entry);
                continue;
            }
            for inner in sorted_children(&entry) {
                if is_game_file(&inner) || (inner.is_dir() && looks_like_game(&inner)) {
                    found.push(inner);
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一个测试独占的临时目录，测试结束自动删除。
    /// A temporary directory owned by one test, removed when it ends.
    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "kirisame-scanner-test-{}-{tag}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create the temporary directory");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn titles_come_from_the_file_name_without_brackets() {
        // 目录和 XP3 都取最后一段。
        // Both a folder and an XP3 give their last element.
        assert_eq!(title_from_path("/games/沙耶の唄"), "沙耶の唄");
        assert_eq!(title_from_path("/games/Saya no Uta.xp3"), "Saya no Uta");
        assert_eq!(title_from_path("/games/Saya no Uta.XP3"), "Saya no Uta");
        // 开头的方括号段去掉，中间的保留。
        // Leading bracketed groups go, one in the middle stays.
        assert_eq!(
            title_from_path("/games/[221222][nitroplus]沙耶の唄"),
            "沙耶の唄"
        );
        assert_eq!(
            title_from_path("/games/[English] Title [extra]"),
            "Title [extra]"
        );
        // 通用内容名取上一级目录。
        // A generic content name gives the folder above.
        assert_eq!(title_from_path("/games/沙耶の唄/data.xp3"), "沙耶の唄");
        assert_eq!(title_from_path("/games/Clannad/PATCH.XP3"), "Clannad");
        // 不通用的名字不动。A name of its own stays.
        assert_eq!(title_from_path("/games/沙耶の唄/chapter2.xp3"), "chapter2");
        // 空的方括号段不是内容，跳过它。An empty bracket is no group; it is skipped.
        assert_eq!(title_from_path("/games/[]Title"), "[]Title");
        assert_eq!(title_from_path(""), "");
    }

    #[test]
    fn game_folders_are_recognized_by_their_files() {
        let root = TempRoot::new("markers");
        let dir = root.path().join("game");
        assert!(!looks_like_game(&dir), "a folder that does not exist");
        std::fs::create_dir(&dir).expect("create the folder");
        assert!(!looks_like_game(&dir), "an empty folder");
        std::fs::write(dir.join("nscript.dat"), b"").expect("write a marker");
        assert!(looks_like_game(&dir));
        std::fs::remove_file(dir.join("nscript.dat")).expect("remove the marker");
        std::fs::write(dir.join("readme.txt"), b"").expect("write a file");
        assert!(!looks_like_game(&dir), "a readme is no marker");
        std::fs::write(dir.join("data.xp3"), b"").expect("write an archive");
        assert!(looks_like_game(&dir), "an XP3 makes it a game");
        assert!(is_game_file(&dir.join("data.xp3")));
        assert!(!is_game_file(&dir.join("readme.txt")));
        assert!(!is_game_file(&dir));
    }

    #[test]
    fn scan_finds_games_two_levels_deep() {
        let root = TempRoot::new("scan");
        let game = |name: &str| {
            let dir = root.path().join(name);
            std::fs::create_dir_all(&dir).expect("create the folder");
            std::fs::write(dir.join("startup.tjs"), b"").expect("write a marker");
            dir
        };
        // 各式各样的目录内容。All sorts of folder contents.
        let b_game = game("b game");
        let a_game = game("A game");
        let empty = root.path().join("empty folder");
        std::fs::create_dir(&empty).expect("create the folder");
        let loose = root.path().join("loose.xp3");
        std::fs::write(&loose, b"").expect("write an archive");
        let notes = root.path().join("notes.txt");
        std::fs::write(&notes, b"not a game").expect("write a file");
        // 分类文件夹：里面有一个游戏目录、一个装着 XP3 的目录和一个空目录。分类文件夹
        // 自己不能直接放着 XP3，否则它本身就成了一个游戏目录。
        //
        // A folder for sorting: one game folder, one folder holding an XP3
        // and an empty folder inside. The sorting folder must not hold an XP3
        // itself, or it would be a game folder of its own.
        let sort = root.path().join("sort");
        std::fs::create_dir(&sort).expect("create the folder");
        let nested_game = game("sort/nested");
        let packed = sort.join("packed");
        std::fs::create_dir(&packed).expect("create the folder");
        std::fs::write(packed.join("data.xp3"), b"").expect("write an archive");
        std::fs::create_dir(sort.join("nothing here")).expect("create the folder");
        // 再往下第三层的不算。A third level is not looked at.
        game("sort/second level/third level");

        // 按名字排序，不分大小写；空目录、普通文件和第三层都不在结果里。
        // Sorted by name regardless of case; the empty folder, the plain
        // file and the third level are left out.
        let expected = [a_game, b_game, loose, nested_game, packed];
        let mut expected: Vec<String> = expected
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        expected.sort();
        let mut found: Vec<String> = scan(root.path())
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        found.sort();
        assert_eq!(found, expected);
        assert!(!found.is_empty());
        // 打不开的目录给出空表。A directory that cannot be read gives nothing.
        assert!(scan(&root.path().join("nowhere")).is_empty());
    }
}
