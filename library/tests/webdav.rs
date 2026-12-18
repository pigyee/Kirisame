// SPDX-License-Identifier: AGPL-3.0-only
//! WebDAV 客户端的集成测试：自己启动 `tests/library/webdav-test-server.py`，对着它把
//! 连接、列目录、建目录、上传、下载、删除走一遍。对应 C++ 版的
//! `tests/library/webdav_client_test.cpp`，区别是服务器不用手工启动，`cargo test`
//! 会一并跑。
//!
//! Integration test of the WebDAV client: it starts
//! `tests/library/webdav-test-server.py` itself and runs a connect / list /
//! MKCOL / upload / download / delete cycle against it. It corresponds to
//! `tests/library/webdav_client_test.cpp` of the C++ version, except that the
//! server does not have to be started by hand; `cargo test` runs it too.

mod support;

use std::net::TcpListener;
use std::path::Path;

use kirisame_library::webdav::{DavItem, WebDavClient};
use support::{PASSWORD, TestServer, USER};

/// 列表里的路径，按字典序。
/// The paths of a listing, in lexicographic order.
fn paths(items: &[DavItem]) -> Vec<String> {
    let mut paths: Vec<String> = items.iter().map(|item| item.path.clone()).collect();
    paths.sort();
    paths
}

/// 没有服务器在监听的地址。An address where nothing is listening.
fn closed_port() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port())
}

#[test]
fn webdav_round_trip_against_the_test_server() {
    let server = TestServer::start();
    let dav = WebDavClient::new(&server.url, USER, PASSWORD);
    std::fs::create_dir_all(&server.work).expect("create the work directory");

    // ---- 连接与列目录 -----------------------------------------------------
    // Connection and listing.
    dav.test_connection().expect("test_connection");
    assert!(dav.list("").expect("list the root").is_empty());

    // ---- 建目录 -----------------------------------------------------------
    // MKCOL.
    dav.mkdir_deep("kr2test/sub/dir").expect("mkdir_deep");
    let listed = dav.list("kr2test/sub").expect("list a created folder");
    assert_eq!(
        paths(&listed),
        ["kr2test/sub/dir".to_owned()],
        "the created folder has to show up once, and only once"
    );
    assert!(listed[0].is_dir);

    // ---- 上传，然后列表里能看到 -------------------------------------------
    // Upload, then it shows up in the listing.
    let content = b"hello webdav\n".to_vec();
    let local = server.work.join("upload.txt");
    std::fs::write(&local, &content).expect("write the file to upload");
    dav.upload_file(&local, "kr2test/sub/dir/file.txt")
        .expect("upload_file");

    // 文件名带空格和中文：URL 里是编码的，列表里必须是解码后的。
    // A file name with a space and Chinese characters: encoded in the URL,
    // decoded in the listing.
    let unicode_name = "沙耶 之歌.dat";
    let unicode_content = "さやか".as_bytes().to_vec();
    let unicode_local = server.work.join("unicode-upload.txt");
    std::fs::write(&unicode_local, &unicode_content).expect("write the unicode file");
    dav.upload_file(&unicode_local, &format!("kr2test/sub/dir/{unicode_name}"))
        .expect("upload a file with a unicode name");

    let listed = dav
        .list("kr2test/sub/dir")
        .expect("list the uploaded files");
    assert_eq!(
        paths(&listed),
        [
            "kr2test/sub/dir/file.txt".to_owned(),
            format!("kr2test/sub/dir/{unicode_name}")
        ]
    );
    let file = &listed[0];
    assert!(!file.is_dir);
    assert_eq!(file.size, content.len() as i64);
    assert!(file.mtime > 0, "the server reports a modification time");

    // ---- 下载，内容一致，不留临时文件 -------------------------------------
    // Download: same content, no temporary file left behind.
    let downloaded = server.work.join("downloaded.txt");
    dav.download_file("kr2test/sub/dir/file.txt", &downloaded)
        .expect("download_file");
    assert_eq!(std::fs::read(&downloaded).unwrap(), content);
    assert!(
        !downloaded.with_extension("txt.kr2dl").exists(),
        "the .kr2dl temporary file must be renamed away"
    );

    let unicode_downloaded = server.work.join("unicode.dat");
    dav.download_file(
        &format!("kr2test/sub/dir/{unicode_name}"),
        &unicode_downloaded,
    )
    .expect("download the file with the unicode name");
    assert_eq!(std::fs::read(&unicode_downloaded).unwrap(), unicode_content);

    // 下载会覆盖已有文件。A download overwrites an existing file.
    dav.download_file(&format!("kr2test/sub/dir/{unicode_name}"), &downloaded)
        .expect("download over an existing file");
    assert_eq!(std::fs::read(&downloaded).unwrap(), unicode_content);

    // ---- 不存在的东西 -----------------------------------------------------
    // Things that do not exist.
    assert!(
        dav.list("missing-dir")
            .expect("a missing folder lists as empty")
            .is_empty()
    );
    dav.remove("missing-dir")
        .expect("removing a missing file is not an error");
    dav.refresh_listing("missing-dir")
        .expect("refreshing a missing folder is not an error");
    let missing = dav.download_file("missing.bin", &server.work.join("missing.bin"));
    assert!(
        matches!(&missing, Err(message) if message.contains("HTTP 404")),
        "downloading a missing file fails with 404, got {missing:?}"
    );
    assert!(!server.work.join("missing.bin.kr2dl").exists());

    // ---- 刷新列表缓存（Depth 0 的 PROPFIND）-------------------------------
    // Refreshing a cached listing (PROPFIND with Depth 0).
    dav.refresh_listing("kr2test/sub").expect("refresh_listing");

    // ---- 删除整棵子树 -----------------------------------------------------
    // Deleting a whole subtree.
    dav.remove("kr2test").expect("remove");
    assert!(dav.list("").expect("list the root again").is_empty());

    // ---- 认证失败和网络不通 ------------------------------------------------
    // Failed authentication and an unreachable server.
    let wrong_password = WebDavClient::new(&server.url, USER, "wrong-password");
    let refused = wrong_password.test_connection();
    assert!(
        matches!(&refused, Err(message) if message.contains("HTTP 401")),
        "a wrong password fails with 401, got {refused:?}"
    );
    assert!(
        wrong_password.upload_file(&local, "kr2test/x.txt").is_err(),
        "a wrong password must not upload anything"
    );
    assert!(dav.list("").expect("list the root").is_empty());

    let offline_url = closed_port();
    let offline = WebDavClient::new(&offline_url, USER, PASSWORD);
    let unreachable = offline.test_connection();
    assert!(
        matches!(&unreachable, Err(message) if message.contains("HTTP 0")),
        "an unreachable server is a transport failure, got {unreachable:?}"
    );

    // ---- 上传一个读不到的本地文件 -----------------------------------------
    // Uploading a local file that cannot be read.
    let absent: &Path = &server.work.join("not-there.txt");
    let cannot_read = dav.upload_file(absent, "kr2test/never-created.txt");
    assert!(
        matches!(&cannot_read, Err(message) if message.contains("cannot read")),
        "got {cannot_read:?}"
    );
}

#[test]
fn a_missing_python_is_reported_clearly() {
    // 这台机器没有 python3 时，上面那个测试的 expect 会带着这句话失败，提示需要装
    // python3。这里只验证脚本路径算对了，避免拼错目录后长期没人发现。
    //
    // On a machine without python3 the test above fails at its `expect` with
    // a message saying so. This only checks that the script path is right, so
    // that a mistyped directory does not go unnoticed.
    let script = support::SERVER_SCRIPT;
    assert!(
        Path::new(script).is_file(),
        "test server script not found at {script}"
    );
}
