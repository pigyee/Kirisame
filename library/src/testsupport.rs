// SPDX-License-Identifier: AGPL-3.0-only
//! 只在测试里用的工具：一个迷你 HTTP 服务器，按顺序回放预设的响应，并记下收到的
//! 请求。`http.rs`、`vndb.rs`、`touchgal.rs`、`cover.rs` 的测试用它冒充远端服务器，
//! 这样限速重试、换镜像之类的逻辑不用连真实服务器就能测。
//!
//! Helpers for tests only: a tiny HTTP server that replays canned responses in
//! order and records the requests it received. The tests of `http.rs`,
//! `vndb.rs`, `touchgal.rs` and `cover.rs` use it to impersonate the remote
//! servers, so logic such as rate-limit retries or switching mirrors can be
//! tested without touching the real ones.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// 服务器收到的一个请求。
/// One request as received by the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordedRequest {
    /// HTTP 动词。HTTP verb.
    pub method: String,
    /// 请求行里的路径和查询串。Path and query from the request line.
    pub path: String,
    /// 请求头，名字统一转成了小写。
    /// Headers, with the names lowercased.
    pub headers: Vec<(String, String)>,
    /// 请求体。Request body.
    pub body: Vec<u8>,
}

impl RecordedRequest {
    /// 按名字（不分大小写）取一个请求头的值。
    /// Value of the header with this name (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// 预设的一条响应。
/// One canned response.
#[derive(Clone, Debug)]
pub(crate) struct Reply {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// 回答之前先等一会儿，用来测试超时。
    /// Wait this long before answering; for timeout tests.
    pub delay: Option<Duration>,
}

impl Reply {
    /// 任意状态码的响应，不带响应体。
    /// A response with any status code and no body.
    pub fn status(status: u16, reason: &str) -> Self {
        Self {
            status,
            reason: reason.to_owned(),
            headers: Vec::new(),
            body: Vec::new(),
            delay: None,
        }
    }

    /// `200 OK`。A `200 OK` response.
    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self {
            body: body.into(),
            ..Self::status(200, "OK")
        }
    }

    /// 设置响应体。Sets the body.
    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    /// 加一个响应头。`Content-Length` 默认按响应体长度自动填写，除非在这里指定。
    ///
    /// Adds a header. `Content-Length` is filled in from the body length
    /// unless it is given here.
    pub fn with_header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_owned(), value.into()));
        self
    }

    /// 回答之前先等一会儿。Wait before answering.
    pub fn delayed(mut self, delay: Duration) -> Self {
        self.delay = Some(delay);
        self
    }
}

/// 运行中的迷你服务器。
/// The running tiny server.
pub(crate) struct CannedServer {
    /// 形如 `http://127.0.0.1:54321`。Like `http://127.0.0.1:54321`.
    pub url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl CannedServer {
    /// 启动服务器。每来一个连接就取走下一条响应，响应用完后新连接直接被关闭。
    ///
    /// Starts the server. Every connection consumes the next reply; once the
    /// replies are used up, new connections are simply closed.
    pub fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        std::thread::spawn(move || {
            // 一次只处理一个连接，请求的先后顺序因此是确定的。
            // One connection at a time, so the order of the requests is
            // deterministic.
            for reply in replies {
                let Ok((stream, _)) = listener.accept() else {
                    return;
                };
                let Some(request) = read_request(&stream) else {
                    continue;
                };
                log.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(request);
                if let Some(delay) = reply.delay {
                    std::thread::sleep(delay);
                }
                let _ = write_reply(stream, &reply);
            }
        });
        Self { url, requests }
    }

    /// 到目前为止收到的请求，按到达顺序。
    /// The requests received so far, in order of arrival.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// 读完请求行、请求头和请求体。
/// Reads the request line, the headers and the body.
fn read_request(stream: &TcpStream) -> Option<RecordedRequest> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();

    let mut headers = Vec::new();
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 || line == "\r\n" {
            break;
        }
        let (name, value) = line.trim_end().split_once(':')?;
        let name = name.to_ascii_lowercase();
        let value = value.trim().to_owned();
        if name == "content-length" {
            length = value.parse().unwrap_or(0);
        }
        headers.push((name, value));
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    Some(RecordedRequest {
        method,
        path,
        headers,
        body,
    })
}

/// 写出一条响应。响应体的长度要是不对，关掉连接就是结束。
///
/// Writes a reply. When the body length does not match, closing the
/// connection is the end of it.
fn write_reply(mut stream: TcpStream, reply: &Reply) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nConnection: close\r\n",
        reply.status, reply.reason
    );
    let declares_length = reply
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    if !declares_length {
        head.push_str(&format!("Content-Length: {}\r\n", reply.body.len()));
    }
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&reply.body)
}

/// 每个测试独占的临时目录，离开作用域时连同内容一起删除。
/// A temporary directory owned by one test; removed with its contents on
/// drop.
pub(crate) struct ScratchDir {
    path: PathBuf,
}

impl ScratchDir {
    /// 在系统临时目录下建一个新的空目录，名字里带上 `tag` 方便辨认。
    ///
    /// Creates a fresh empty directory under the system temporary directory;
    /// `tag` goes into its name to make it easy to tell apart.
    pub fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "kirisame-{tag}-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create the scratch directory");
        Self { path }
    }

    /// 临时目录本身。The directory itself.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 临时目录下的一个路径。A path below the temporary directory.
    pub fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
