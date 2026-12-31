// SPDX-License-Identifier: AGPL-3.0-only
//! 存档同步的端到端测试：对着一个真正的 WebDAV 服务器（Python 写的测试服务器）把
//! "打包、上传、删掉本地、下载恢复"整个流程走一遍。对应 C++ 版的
//! `tests/library/sync_e2e_test.cpp`。
//!
//! End-to-end test of the save sync: runs the whole "pack, upload, wipe the
//! local saves, download and restore" cycle against a real WebDAV server (the
//! Python test server). It corresponds to `tests/library/sync_e2e_test.cpp`
//! of the C++ version.

mod support;

use std::fs;
use std::path::Path;

use kirisame_library::db::Database;
use kirisame_library::model::Game;
use kirisame_library::sync::{ARCHIVE_NAME, Direction, SyncOutcome, SyncService, SyncStore};
use kirisame_library::webdav::{DavItem, WebDavClient};
use support::{PASSWORD, TestServer, USER};

/// 远端基路径。The remote base folder.
const BASE: &str = "kirisame-e2e";

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).expect("create the parent folder");
    fs::write(path, content).expect("write the file");
}

/// 列表里的路径，按字典序。The paths of a listing, in lexicographic order.
fn paths(items: &[DavItem]) -> Vec<String> {
    let mut paths: Vec<String> = items.iter().map(|item| item.path.clone()).collect();
    paths.sort();
    paths
}

/// 断言一次同步的结果。Checks the outcome of one sync.
fn assert_sync(outcome: SyncOutcome, direction: Direction, transferred: i32) {
    assert!(
        outcome.ok,
        "{direction:?} failed: {:?}",
        outcome.log.messages
    );
    assert_eq!(
        outcome.transferred, transferred,
        "{direction:?} transferred the wrong number of files: {:?}",
        outcome.log.messages
    );
}

#[test]
fn saves_round_trip_through_the_webdav_server() {
    let server = TestServer::start();
    fs::create_dir_all(&server.work).expect("create the work directory");
    let dav = WebDavClient::new(&server.url, USER, PASSWORD);
    let service = SyncService::with(Some(dav.clone()), BASE, server.work.join("sync-tmp"));
    let db = Database::open_in_memory().expect("open the in-memory database");

    // ---- 一个匹配了 VNDB 的游戏 -------------------------------------------
    // A game matched on VNDB.
    //
    // 存档范围里有 savedata/、一个散落的 .sav、Config/，以及一个不能进压缩包的
    // readme.txt；savedata/ 里还有一个空文件夹，要能原样恢复。
    //
    // The scope holds savedata/, a loose .sav and Config/, plus a readme.txt
    // that must stay out of the archive; savedata/ also contains an empty
    // folder that has to come back.
    let game_dir = server.work.join("game");
    write(&game_dir.join("savedata/save1.dat"), "save-one-payload");
    write(&game_dir.join("savedata/nested/deep.sav"), "nested-save");
    write(&game_dir.join("save2.sav"), "save-two-payload");
    write(&game_dir.join("Config/config.ini"), "[game]\nvolume=7\n");
    write(&game_dir.join("readme.txt"), "not a save");
    fs::create_dir_all(game_dir.join("savedata/empty")).expect("create the empty folder");
    let game = Game {
        id: 1,
        path: game_dir.to_string_lossy().into_owned(),
        name: "e2e-vndb".to_owned(),
        vndb_id: "v99999".to_owned(),
        ..Default::default()
    };

    // ---- 上传：打包 4 个文件，readme.txt 不在其中 --------------------------
    // Upload: 4 files packed, readme.txt not among them.
    assert_sync(
        service.sync(&db, &game, Direction::Upload),
        Direction::Upload,
        4,
    );
    let archive = format!("{BASE}/v99999/{ARCHIVE_NAME}");
    let listed = dav
        .list(&format!("{BASE}/v99999"))
        .expect("list the remote game folder");
    assert_eq!(paths(&listed), [archive.as_str()]);
    assert!(!listed[0].is_dir);
    assert!(listed[0].size > 0);
    // 记账。The bookkeeping.
    let entry = db
        .archive_entry(game.id)
        .expect("read the sync records")
        .expect("the upload is recorded");
    assert_eq!(
        (entry.rel_path.as_str(), entry.size),
        (ARCHIVE_NAME, listed[0].size)
    );

    // ---- 下载：清掉本地存档，从压缩包恢复 ---------------------------------
    // Download: wipe the local saves, restore from the archive.
    fs::remove_dir_all(game_dir.join("savedata")).expect("remove savedata");
    fs::remove_dir_all(game_dir.join("Config")).expect("remove Config");
    fs::remove_file(game_dir.join("save2.sav")).expect("remove save2.sav");
    assert_sync(
        service.sync(&db, &game, Direction::Download),
        Direction::Download,
        4,
    );
    for (rel, wanted) in [
        ("savedata/save1.dat", "save-one-payload"),
        ("savedata/nested/deep.sav", "nested-save"),
        ("save2.sav", "save-two-payload"),
        ("Config/config.ini", "[game]\nvolume=7\n"),
    ] {
        assert_eq!(
            fs::read_to_string(game_dir.join(rel)).unwrap_or_else(|_| panic!("read {rel}")),
            wanted,
            "{rel}"
        );
    }
    assert!(
        game_dir.join("savedata/empty").is_dir(),
        "the empty folder savedata/empty was not restored"
    );
    assert_eq!(
        fs::read_to_string(game_dir.join("readme.txt")).unwrap(),
        "not a save"
    );

    // ---- 没有匹配 VNDB 的游戏落在 g<编号> 下 --------------------------------
    // A game without a VNDB id lands under g<id>.
    let other_dir = server.work.join("game2");
    write(&other_dir.join("save1.sav"), "fallback-save");
    let other = Game {
        id: 2,
        path: other_dir.to_string_lossy().into_owned(),
        name: "e2e-fallback".to_owned(),
        ..Default::default()
    };
    assert_sync(
        service.sync(&db, &other, Direction::Upload),
        Direction::Upload,
        1,
    );
    let listed = dav
        .list(&format!("{BASE}/g2"))
        .expect("list the fallback folder");
    assert_eq!(
        paths(&listed),
        [format!("{BASE}/g2/{ARCHIVE_NAME}").as_str()]
    );

    // ---- 云端的存档可以删除，删过之后再删也不报错 ---------------------------
    // The remote saves can be deleted; deleting again is not an error.
    let outcome = service.delete_remote_saves(&game);
    assert!(outcome.ok, "{:?}", outcome.log.messages);
    assert!(
        dav.list(&format!("{BASE}/v99999"))
            .expect("list after the delete")
            .is_empty()
    );
    let outcome = service.delete_remote_saves(&game);
    assert!(outcome.ok, "deleting a missing archive is not an error");

    // ---- 从没上传过的游戏下载不了 ------------------------------------------
    // Nothing to download for a game that was never uploaded.
    let fresh = Game {
        id: 3,
        path: server.work.join("game3").to_string_lossy().into_owned(),
        name: "never-synced".to_owned(),
        vndb_id: "v1".to_owned(),
        ..Default::default()
    };
    fs::create_dir_all(&fresh.path).expect("create the folder");
    let outcome = service.sync(&db, &fresh, Direction::Download);
    assert!(!outcome.ok);
    assert_eq!(
        outcome.log.messages,
        [format!(
            "download saves.tar: GET {BASE}/v1/{ARCHIVE_NAME}: HTTP 404 (nothing uploaded yet?)"
        )]
    );

    // ---- 本地存档可以删除 ---------------------------------------------------
    // The local saves can be deleted.
    let outcome = kirisame_library::sync::delete_local_saves(&game);
    assert!(outcome.ok);
    assert_eq!(outcome.transferred, 4, "{:?}", outcome.log.messages);
    assert!(!game_dir.join("savedata/save1.dat").exists());
    assert!(!game_dir.join("save2.sav").exists());
    assert!(
        game_dir.join("readme.txt").is_file(),
        "out-of-scope files stay"
    );

    // 收尾：删掉远端的测试文件夹（尽力而为）。
    // Tidy up: remove the remote test folders (best effort).
    let _ = dav.remove(&format!("{BASE}/v99999"));
    let _ = dav.remove(&format!("{BASE}/g2"));
    let _ = dav.remove(BASE);
}

/// ONS 游戏的存档：槽位存档、全局旗标，以及 onsyuri 自己写的 envdata、kidoku.dat
/// 和 sav/ 备份目录，都跟着一起同步；游戏脚本和归档不在范围内。
///
/// The saves of an ONS game: the slots, the global flags and the envdata,
/// kidoku.dat and sav/ backup that onsyuri writes itself all travel together;
/// the script and the archive stay out of the scope.
#[test]
fn ons_saves_round_trip_through_the_webdav_server() {
    let server = TestServer::start();
    fs::create_dir_all(&server.work).expect("create the work directory");
    let dav = WebDavClient::new(&server.url, USER, PASSWORD);
    let service = SyncService::with(Some(dav.clone()), BASE, server.work.join("sync-tmp"));
    let db = Database::open_in_memory().expect("open the in-memory database");

    let game_dir = server.work.join("ons-game");
    let saves = [
        ("save0.dat", "slot-zero"),
        ("gloval.sav", "global-flags"),
        ("envdata", "environment"),
        ("kidoku.dat", "already-read"),
        ("sav/save0.dat", "slot-zero-backup"),
    ];
    write(&game_dir.join("nscript.dat"), "-- the game script --");
    write(&game_dir.join("arc.nsa"), "archive");
    for (rel, content) in saves {
        write(&game_dir.join(rel), content);
    }
    // 加入时没有记引擎（-1）：靠目录里的标记识别出是 ONS 游戏。
    // Added without a recorded engine (-1): the markers in the folder make
    // it an ONS game.
    let game = Game {
        id: 7,
        path: game_dir.to_string_lossy().into_owned(),
        name: "e2e-ons".to_owned(),
        ..Default::default()
    };

    // ---- 上传：5 个存档文件，脚本和归档不在其中 ------------------------------
    // Upload: 5 save files; the script and the archive are not among them.
    assert_sync(
        service.sync(&db, &game, Direction::Upload),
        Direction::Upload,
        5,
    );

    // ---- 下载：清掉本地存档，从压缩包恢复 -----------------------------------
    // Download: wipe the local saves, restore from the archive.
    for (rel, _) in saves {
        fs::remove_file(game_dir.join(rel)).expect("remove the save");
    }
    assert_sync(
        service.sync(&db, &game, Direction::Download),
        Direction::Download,
        5,
    );
    for (rel, wanted) in saves {
        assert_eq!(
            fs::read_to_string(game_dir.join(rel)).unwrap_or_else(|_| panic!("read {rel}")),
            wanted,
            "{rel}"
        );
    }
    assert_eq!(
        fs::read_to_string(game_dir.join("nscript.dat")).unwrap(),
        "-- the game script --"
    );

    // 收尾：删掉远端的测试文件夹（尽力而为）。
    // Tidy up: remove the remote test folder (best effort).
    let _ = dav.remove(&format!("{BASE}/g7"));
    let _ = dav.remove(BASE);
}
