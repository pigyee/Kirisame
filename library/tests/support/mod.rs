// SPDX-License-Identifier: AGPL-3.0-only
//! 集成测试共用的工具：启动 `tests/library/webdav-test-server.py` 这个 WebDAV 测试
//! 服务器。`webdav.rs` 和 `sync.rs` 两个测试文件都用它。
//!
//! Helpers shared by the integration tests: starts the WebDAV test server
//! `tests/library/webdav-test-server.py`. Used by both `webdav.rs` and
//! `sync.rs`.

use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// 测试服务器脚本。The test server script.
pub const SERVER_SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tests/library/webdav-test-server.py"
);

/// 服务器要求的账号。The account the server expects.
pub const USER: &str = "tester";
/// 服务器要求的密码。The password the server expects.
pub const PASSWORD: &str = "secret";

/// 运行中的测试服务器。离开作用域时结束进程并删除它的临时目录。
///
/// The running test server. Leaving the scope ends the process and removes
/// its temporary directory.
pub struct TestServer {
    child: Option<Child>,
    /// 形如 `http://127.0.0.1:54321`，不带结尾的斜杠。
    /// Like `http://127.0.0.1:54321`, without a trailing slash.
    pub url: String,
    /// 服务器对外提供的目录。The directory the server serves.
    pub root: PathBuf,
    /// 放临时文件的目录，在服务器目录之外，免得出现在列表里。
    /// For scratch files; outside the served directory so that they do not
    /// show up in listings.
    pub work: PathBuf,
}

impl TestServer {
    /// 启动服务器并等到它开始监听。
    /// Starts the server and waits until it is listening.
    pub fn start() -> Self {
        // 先向系统要一个空闲端口，再交给服务器监听。
        // Ask the system for a free port first, then hand it to the server.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
        let port = listener
            .local_addr()
            .expect("local address of the listener")
            .port();
        drop(listener);

        let tag = format!("{}-{port}", std::process::id());
        let root = std::env::temp_dir().join(format!("kirisame-webdav-root-{tag}"));
        let work = std::env::temp_dir().join(format!("kirisame-webdav-work-{tag}"));
        let mut child = Command::new("python3")
            .arg("-I")
            .arg(SERVER_SCRIPT)
            .arg(port.to_string())
            .arg(&root)
            .arg(USER)
            .arg(PASSWORD)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start webdav-test-server.py (python3 is needed for this test)");

        // 等到服务器开始监听；它要是提前退出就直接报错。
        // Wait for the server to listen; if it exits early, fail right away.
        let deadline = Instant::now() + Duration::from_secs(15);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            if let Some(status) = child.try_wait().expect("wait for the test server") {
                panic!("webdav-test-server.py exited early with {status}");
            }
            assert!(
                Instant::now() < deadline,
                "webdav-test-server.py did not start listening"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        Self {
            child: Some(child),
            url: format!("http://127.0.0.1:{port}"),
            root,
            work,
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(&self.work);
    }
}
