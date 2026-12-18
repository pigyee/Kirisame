// SPDX-License-Identifier: AGPL-3.0-only
//! 封面缓存：把 VNDB / TouchGal 的封面下载到数据目录的 `covers/` 下，下载时就缩小并
//! 统一转成 JPEG。对应 C++ 版的 `CoverCache.cpp`。
//!
//! 文件名是封面地址的 SHA-1，所以同一个地址永远对应同一个文件，与内容无关；扩展名
//! 一律是 `.jpg`，因为图片在入库时就转成了 JPEG。
//!
//! VNDB 的原图能到 1000×1500、好几 MB，而封面网格和详情页显示的尺寸小得多，所以缓存
//! 里只留缩小后的版本（不超过 320×480），网格不必为每张封面占一大块内存。
//!
//! 下载、解码都是阻塞的：同步的 [`CoverCache::fetch`] 放到后台线程调用，或者直接用
//! [`CoverCache::fetch_async`]，它在界面线程里回调结果。
//!
//! 与 C++ 版的差别：C++ 先把下载内容写到 `.part` 文件再解码，这里直接在内存里解码，
//! 成功后才原子地写出最终的 JPEG，所以中途失败不会留下任何文件。
//!
//! The cover cache: downloads covers from VNDB / TouchGal into `covers/`
//! under the data directory, downscaling them and converting them to JPEG on
//! the way in; the counterpart of `CoverCache.cpp` in the C++ version.
//!
//! The file name is the SHA-1 of the cover URL, so one URL always maps to one
//! file whatever the content; the extension is always `.jpg`, because images
//! are converted to JPEG when they enter the cache.
//!
//! VNDB originals reach 1000x1500 and several megabytes while the cover grid
//! and the detail page show a small fraction of that, so only the downscaled
//! version is kept (within 320x480) and the grid does not hold a large
//! texture per cover.
//!
//! Downloading and decoding block: call the synchronous
//! [`CoverCache::fetch`] on a background thread, or simply use
//! [`CoverCache::fetch_async`], which reports its result on the UI thread.
//!
//! Difference from the C++ version: there the download goes to a `.part`
//! file which is then decoded; here the bytes are decoded in memory and the
//! final JPEG is written atomically once it is ready, so a failure on the way
//! leaves no file behind.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gdk_pixbuf::prelude::*;
use gdk_pixbuf::{InterpType, Pixbuf, PixbufLoader};

use crate::http::{HttpRequest, perform, run_async, write_file_atomic};

/// 缓存里封面的最大宽度。Maximum width of a cached cover.
pub const MAX_WIDTH: i32 = 320;

/// 缓存里封面的最大高度。Maximum height of a cached cover.
pub const MAX_HEIGHT: i32 = 480;

/// 下载一个封面的时间上限。Time limit for downloading one cover.
const TIMEOUT: Duration = Duration::from_secs(30);

/// 写 JPEG 时用的质量（1 到 100）。JPEG quality used when writing (1 to 100).
const JPEG_QUALITY: &str = "88";

/// 正在下载的回调：拿到本地路径（失败时为 `None`）。
/// A callback waiting for a download; gets the local path (`None` on failure).
type FetchDone = Box<dyn FnOnce(Option<PathBuf>) + Send>;

/// 封面缓存。一个实例对应一个目录。
/// The cover cache. One instance per directory.
#[derive(Clone)]
pub struct CoverCache {
    dir: PathBuf,
    /// 正在下载的地址，以及等它完成的回调。克隆出来的实例共用这一份。
    /// URLs being downloaded right now, with the callbacks waiting for them.
    /// Clones share this one map.
    inflight: std::sync::Arc<std::sync::Mutex<HashMap<String, Vec<FetchDone>>>>,
}

impl fmt::Debug for CoverCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 回调打印不出来，只打印目录。
        // Callbacks cannot be printed; only the directory is.
        f.debug_struct("CoverCache")
            .field("dir", &self.dir)
            .finish()
    }
}

impl Default for CoverCache {
    /// 使用数据目录下的 `covers/`（见 [`crate::paths::covers_dir`]）。
    /// Uses `covers/` under the data directory (see [`crate::paths::covers_dir`]).
    fn default() -> Self {
        Self::in_dir(crate::paths::covers_dir())
    }
}

impl CoverCache {
    /// 使用默认目录的缓存。A cache in the default directory.
    pub fn new() -> Self {
        Self::default()
    }

    /// 使用指定目录的缓存。测试时用临时目录。
    /// A cache in a given directory; tests use a temporary one.
    pub fn in_dir(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            inflight: Default::default(),
        }
    }

    /// 缓存目录。The cache directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 创建缓存目录（仅本用户可访问）。已经存在时什么也不做。
    ///
    /// Creates the cache directory (accessible to this user only). Does
    /// nothing when it already exists.
    pub fn init(&self) -> io::Result<()> {
        // 封面不是机密，但数据目录下的其他东西是，整个目录统一 0700。
        // Covers are not secret, but other things in the data directory are;
        // the whole tree keeps 0700.
        crate::paths::create_private_dir(&self.dir)
    }

    /// `url` 对应的本地文件路径；地址为空时为 `None`。文件不一定已经存在。
    ///
    /// The local path for `url`; `None` for an empty URL. The file need not
    /// exist yet.
    pub fn path_for(&self, url: &str) -> Option<PathBuf> {
        if url.is_empty() {
            return None;
        }
        let mut checksum = glib::Checksum::new(glib::ChecksumType::Sha1)?;
        checksum.update(url.as_bytes());
        let digest = checksum.string()?;
        Some(self.dir.join(format!("{digest}.jpg")))
    }

    /// 下载封面（或者直接返回已经缓存的那份）。成功时得到本地路径，失败时得到
    /// `None`。阻塞调用，放到后台线程使用。
    ///
    /// Downloads the cover, or returns the cached copy. Gives the local path
    /// on success and `None` on failure. Blocks; use on a background thread.
    pub fn fetch(&self, url: &str) -> Option<PathBuf> {
        let local = self.path_for(url)?;
        // 已经缓存过：不再联网。
        // Already cached: no network round trip.
        if local.is_file() {
            return Some(local);
        }
        self.init().ok()?;
        match self.download(url) {
            Ok(jpeg) => write_file_atomic(&local, &jpeg).ok().map(|()| local),
            Err(_) => None,
        }
    }

    /// [`CoverCache::fetch`] 的异步形式：在后台线程下载，然后在界面线程里调用
    /// `done`，参数是本地路径（失败时为 `None`）。
    ///
    /// 同一个地址已经在下载时不再发第二个请求：`done` 排在那次下载后面，完成后拿到
    /// 同样的结果。游戏库每刷新一次网格都会为每个缺封面的游戏调用这里，没有这一步，
    /// 连续刷新会反复下载同一张封面。
    ///
    /// The asynchronous form of [`CoverCache::fetch`]: downloads on a
    /// background thread, then calls `done` on the UI thread with the local
    /// path (`None` on failure).
    ///
    /// While the URL is already being downloaded, no second request goes out:
    /// `done` is queued behind that download and gets the same result. The
    /// library calls this for every game whose cover is missing each time the
    /// grid refreshes; without this step, repeated refreshes would download
    /// the same cover over and over.
    pub fn fetch_async(&self, url: &str, done: impl FnOnce(Option<PathBuf>) + Send + 'static) {
        {
            let mut inflight = self.lock_inflight();
            if let Some(waiters) = inflight.get_mut(url) {
                waiters.push(Box::new(done));
                return;
            }
            inflight.insert(url.to_owned(), Vec::new());
        }
        let cache = self.clone();
        let url = url.to_owned();
        run_async(
            move || {
                let path = cache.fetch(&url);
                // 无论成败都把等待的回调一起取走。后台线程里的 panic 会让这一项留在
                // 表里（回调不会被调用）：fetch 只做文件和网络读写，不应该 panic。
                //
                // The waiting callbacks are taken along either way. A panic in
                // the background thread would leave the entry in the map (and
                // the callbacks uncalled): fetch only reads files and the
                // network and is not expected to panic.
                let waiters = cache.lock_inflight().remove(&url).unwrap_or_default();
                (path, waiters)
            },
            move |(path, waiters)| {
                done(path.clone());
                for waiter in waiters {
                    waiter(path.clone());
                }
            },
        );
    }

    /// 取出"正在下载"表并加锁。锁被毒化时直接沿用里面的数据：它只是防止重复下载
    /// 的优化，不值得因为一次 panic 就让封面都加载不出来。
    ///
    /// Locks the map of downloads in flight. A poisoned lock is used as it is:
    /// the map is only an optimization against duplicate downloads and is not
    /// worth making every cover fail over one panic.
    fn lock_inflight(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<FetchDone>>> {
        self.inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 下载并整理成可以直接存进缓存的 JPEG。
    ///
    /// Downloads an image and prepares it as JPEG bytes ready for the cache.
    fn download(&self, url: &str) -> Result<Vec<u8>, ()> {
        let mut request = HttpRequest::get(url);
        request.timeout = TIMEOUT;
        let response = perform(&request);
        if !response.ok() {
            return Err(());
        }
        // 下载到内存的只有原图，缩小并转成 JPEG 之后才落盘，所以网格永远不会为了
        // 一张封面加载几 MB 的原图。
        //
        // Only the original is held in memory; the downscaled JPEG is what
        // goes to disk, so the grid never loads a multi-megabyte original for
        // one cover.
        let loader = PixbufLoader::new();
        loader
            .write_bytes(&glib::Bytes::from_owned(response.body))
            .and_then(|()| loader.close())
            .map_err(|_| ())?;
        let pixbuf = loader.pixbuf().ok_or(())?;
        let pixbuf = downscale(pixbuf).ok_or(())?;
        pixbuf
            .save_to_bufferv("jpeg", &[("quality", JPEG_QUALITY)])
            .map_err(|_| ())
    }

    /// 一次性维护：把缓存里早先存下的、尺寸超过上限的封面缩小。启动时在后台线程
    /// 调用一次。返回处理了多少个文件；不是图片或读不出来的文件原样留着。
    ///
    /// One-time maintenance: downscales cached covers that exceed the limits,
    /// i.e. those stored by an older build. Call it once at start-up on a
    /// background thread. Returns how many files were handled; files that are
    /// not images or cannot be read are left alone.
    pub fn migrate_existing(&self) -> usize {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return 0;
        };
        let mut migrated = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Ok(pixbuf) = Pixbuf::from_file(&path) else {
                continue;
            };
            if pixbuf.width() <= MAX_WIDTH && pixbuf.height() <= MAX_HEIGHT {
                continue;
            }
            let Some(scaled) = downscale(pixbuf) else {
                continue;
            };
            let Ok(jpeg) = scaled.save_to_bufferv("jpeg", &[("quality", JPEG_QUALITY)]) else {
                continue;
            };
            if write_file_atomic(&path, &jpeg).is_ok() {
                migrated += 1;
            }
        }
        migrated
    }

    /// 删除缓存里的全部文件。之后界面通过 `cover_url` 重新下载封面。返回删除了
    /// 多少个文件。
    ///
    /// Deletes every file in the cache. The UI downloads covers again through
    /// `cover_url`. Returns how many files were removed.
    pub fn clear(&self) -> io::Result<usize> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Ok(0);
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// 缓存目录里所有文件的总字节数；目录不存在时为 0。
    ///
    /// Total size in bytes of all files in the cache directory; 0 when the
    /// directory does not exist.
    pub fn size_bytes(&self) -> u64 {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return 0;
        };
        entries
            .flatten()
            .map(|entry| entry.metadata().map(|metadata| metadata.len()).unwrap_or(0))
            .sum()
    }
}

/// 超过 [`MAX_WIDTH`] × [`MAX_HEIGHT`] 时等比缩小到刚好放得下，保持长宽比。
///
/// Scales down to fit within [`MAX_WIDTH`] x [`MAX_HEIGHT`] when larger,
/// keeping the aspect ratio.
fn downscale(pixbuf: Pixbuf) -> Option<Pixbuf> {
    let (width, height) = (pixbuf.width(), pixbuf.height());
    if width <= MAX_WIDTH && height <= MAX_HEIGHT {
        return Some(pixbuf);
    }
    let scale =
        (f64::from(MAX_WIDTH) / f64::from(width)).min(f64::from(MAX_HEIGHT) / f64::from(height));
    let scaled_width = ((f64::from(width) * scale) as i32).max(1);
    let scaled_height = ((f64::from(height) * scale) as i32).max(1);
    // 缩放失败时退回原图，总比没有封面强。
    // Fall back to the original when scaling fails: better than no cover.
    pixbuf
        .scale_simple(scaled_width, scaled_height, InterpType::Bilinear)
        .or(Some(pixbuf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsupport::{CannedServer, Reply, ScratchDir};

    use gdk_pixbuf::Colorspace;

    /// 一个临时目录和建在它下面的缓存。
    ///
    /// A temporary directory with a cache in it.
    struct Scratch {
        // 只为让临时目录活到 Scratch 被丢弃（那时一并删除）。
        // Only here so that the temporary directory lives until the Scratch
        // is dropped, which removes it.
        _root: ScratchDir,
        cache: CoverCache,
    }

    impl Scratch {
        fn new() -> Self {
            let root = ScratchDir::new("cover");
            let cache = CoverCache::in_dir(root.join("covers"));
            Self { _root: root, cache }
        }

        /// 缓存目录里的文件名，按字典序。
        /// File names in the cache directory, sorted.
        fn files(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.cache.dir())
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        }
    }

    /// 造一张纯色的 PNG 图。Makes a plain-colour PNG image.
    fn png(width: i32, height: i32, has_alpha: bool) -> Vec<u8> {
        let pixbuf = Pixbuf::new(Colorspace::Rgb, has_alpha, 8, width, height).unwrap();
        // 像素按 0xRRGGBBAA 写。Pixels are written as 0xRRGGBBAA.
        pixbuf.fill(0x3366ccff);
        pixbuf.save_to_bufferv("png", &[]).unwrap()
    }

    /// 读出缓存文件，返回 (宽, 高, 是否带透明通道)。
    /// Reads a cached file back: (width, height, has alpha).
    fn dimensions(path: &Path) -> (i32, i32, bool) {
        let pixbuf =
            Pixbuf::from_file(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        (pixbuf.width(), pixbuf.height(), pixbuf.has_alpha())
    }

    #[test]
    fn paths_are_keyed_by_the_url() {
        let scratch = Scratch::new();
        // 文件名与 C++ 版完全相同：地址的 SHA-1 加 .jpg。期望值是 Python 的
        // hashlib.sha1 对同一个地址算出来的，与 C++ 版用的 GChecksum 一致。
        //
        // The file name is exactly the C++ version's: the SHA-1 of the URL plus
        // .jpg. The expected values come from Python's hashlib.sha1 for the
        // same URLs, which agrees with the GChecksum the C++ version uses.
        let first = scratch
            .cache
            .path_for("https://t.vndb.org/cv/58/1758.jpg")
            .unwrap();
        assert_eq!(
            first,
            scratch
                .cache
                .dir
                .join("50c3b81b56d3ba146d833191c7895be54d0c5697.jpg")
        );
        let second = scratch
            .cache
            .path_for("https://img.touchgal.ink/banner/a1b2c3.avif")
            .unwrap();
        assert_eq!(
            second,
            scratch
                .cache
                .dir
                .join("6110fd0d24d801d7fe9d2bb1f1ba77faf7557cc4.jpg")
        );
        // 空地址没有封面。An empty URL has no cover.
        assert_eq!(scratch.cache.path_for(""), None);
    }

    #[test]
    fn oversized_covers_are_downscaled_and_saved_as_jpeg() {
        let scratch = Scratch::new();
        // 640×960 带透明通道的 PNG：要缩到 320×480，透明通道也得去掉。
        // A 640x960 PNG with an alpha channel: scaled to 320x480, alpha
        // removed.
        let server = CannedServer::start(vec![Reply::ok(png(640, 960, true))]);
        let url = format!("{}/cover.png", server.url);
        let path = scratch
            .cache
            .fetch(&url)
            .unwrap_or_else(|| panic!("files: {:?}", scratch.files()));
        assert_eq!(path, scratch.cache.path_for(&url).unwrap());
        assert_eq!(dimensions(&path), (320, 480, false));
        // 存的确实是 JPEG。What is stored really is a JPEG.
        assert_eq!(&fs::read(&path).unwrap()[..2], b"\xff\xd8");
        assert_eq!(scratch.files().len(), 1);

        // 又宽又扁的图按宽度算。A wide, flat image is limited by its width.
        let server = CannedServer::start(vec![Reply::ok(png(1600, 200, false))]);
        let path = scratch
            .cache
            .fetch(&format!("{}/wide.png", server.url))
            .unwrap();
        assert_eq!(dimensions(&path).0, 320);
        assert!(dimensions(&path).1 > 0 && dimensions(&path).1 <= 200);
    }

    #[test]
    fn small_covers_keep_their_size() {
        let scratch = Scratch::new();
        let server = CannedServer::start(vec![Reply::ok(png(100, 100, false))]);
        let path = scratch
            .cache
            .fetch(&format!("{}/small.png", server.url))
            .unwrap();
        // 尺寸不变，但仍然统一成 JPEG。
        // Same size, but still normalized to JPEG.
        assert_eq!(dimensions(&path), (100, 100, false));
        assert_eq!(&fs::read(&path).unwrap()[..2], b"\xff\xd8");
    }

    #[test]
    fn cached_covers_are_not_downloaded_again() {
        let scratch = Scratch::new();
        // 服务器只备了一条响应；第二次要是再联网就会失败。
        // The server has a single reply; a second download would fail.
        let server = CannedServer::start(vec![Reply::ok(png(200, 300, false))]);
        let url = format!("{}/cover.png", server.url);
        let first = scratch.cache.fetch(&url).unwrap();
        assert_eq!(scratch.cache.fetch(&url), Some(first));
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn failed_downloads_leave_nothing_behind() {
        let scratch = Scratch::new();
        scratch.cache.init().unwrap();

        let missing = CannedServer::start(vec![Reply::status(404, "Not Found")]);
        assert_eq!(
            scratch.cache.fetch(&format!("{}/gone.jpg", missing.url)),
            None
        );

        // 200 但不是图片（比如一页 HTML 错误提示）。
        // 200, but not an image (an HTML error page, say).
        let html = CannedServer::start(vec![Reply::ok("<html>upgrading</html>")]);
        assert_eq!(
            scratch.cache.fetch(&format!("{}/cover.jpg", html.url)),
            None
        );

        // 连不上。Nothing listening.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let offline = format!("http://{}/cover.jpg", listener.local_addr().unwrap());
        drop(listener);
        assert_eq!(scratch.cache.fetch(&offline), None);

        // 空地址不发请求。An empty URL sends no request.
        assert_eq!(scratch.cache.fetch(""), None);

        assert!(scratch.files().is_empty(), "{:?}", scratch.files());
    }

    #[test]
    fn oversized_files_from_older_builds_are_migrated() {
        let scratch = Scratch::new();
        scratch.cache.init().unwrap();
        // 模拟旧版本留下的缓存：一个超大的"封面"和一个本来就小的，外加一个不是
        // 图片的文件。
        //
        // A cache left by an older build: one oversized "cover", one that is
        // small enough already, and one file that is not an image.
        fs::write(scratch.cache.dir.join("big.jpg"), png(500, 500, false)).unwrap();
        fs::write(scratch.cache.dir.join("small.jpg"), png(120, 160, false)).unwrap();
        fs::write(scratch.cache.dir.join("stray.txt"), b"not an image").unwrap();

        assert_eq!(scratch.cache.migrate_existing(), 1);
        assert_eq!(
            dimensions(&scratch.cache.dir.join("big.jpg")),
            (320, 320, false)
        );
        // 本来就小的那个没被重新编码（内容不变）。
        // The small one was not re-encoded (its content is unchanged).
        assert_eq!(
            fs::read(scratch.cache.dir.join("small.jpg")).unwrap(),
            png(120, 160, false)
        );
        assert_eq!(
            fs::read(scratch.cache.dir.join("stray.txt")).unwrap(),
            b"not an image"
        );
        // 再跑一遍没有东西要处理。A second run has nothing to do.
        assert_eq!(scratch.cache.migrate_existing(), 0);
    }

    #[test]
    fn the_cache_can_be_measured_and_cleared() {
        let scratch = Scratch::new();
        // 目录还不存在时大小是 0，清空也不报错。
        // Before the directory exists the size is 0 and clearing is fine.
        assert_eq!(scratch.cache.size_bytes(), 0);
        assert_eq!(scratch.cache.clear().unwrap(), 0);
        scratch.cache.clear().unwrap();

        let server = CannedServer::start(vec![
            Reply::ok(png(200, 300, false)),
            Reply::ok(png(200, 300, false)),
        ]);
        scratch
            .cache
            .fetch(&format!("{}/a.png", server.url))
            .unwrap();
        scratch
            .cache
            .fetch(&format!("{}/b.png", server.url))
            .unwrap();
        assert_eq!(scratch.files().len(), 2);
        assert!(scratch.cache.size_bytes() > 0);
        assert_eq!(scratch.cache.clear().unwrap(), 2);
        assert!(scratch.files().is_empty());
        assert_eq!(scratch.cache.size_bytes(), 0);
    }

    #[test]
    fn fetch_async_reports_on_the_main_loop() {
        let scratch = Scratch::new();
        let server = CannedServer::start(vec![Reply::ok(png(400, 400, false))]);
        let (sender, receiver) = std::sync::mpsc::channel();
        scratch
            .cache
            .fetch_async(&format!("{}/cover.png", server.url), move |path| {
                let _ = sender.send(path);
            });
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            while glib::MainContext::default().iteration(false) {}
            match receiver.try_recv() {
                Ok(path) => {
                    let path = path.expect("the cover was downloaded");
                    assert!(path.is_file());
                    return;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    panic!("the callback never ran")
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the callback never ran"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 转动默认主循环，直到回调送来 `count` 个结果（超过 10 秒算失败）。
    ///
    /// Turns the default main loop until the callbacks have delivered
    /// `count` results (failing after 10 seconds).
    fn collect_results(
        receiver: &std::sync::mpsc::Receiver<Option<PathBuf>>,
        count: usize,
    ) -> Vec<Option<PathBuf>> {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut results = Vec::new();
        while results.len() < count {
            while glib::MainContext::default().iteration(false) {}
            while let Ok(path) = receiver.try_recv() {
                results.push(path);
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the callbacks never ran"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        results
    }

    #[test]
    fn a_cover_being_downloaded_is_not_requested_twice() {
        let scratch = Scratch::new();
        // 回应拖慢一点，保证第二个请求来得及排在第一个后面。
        // The reply is slowed down so the second request is sure to arrive
        // while the first is still running.
        let server = CannedServer::start(vec![
            Reply::ok(png(200, 300, false)).delayed(Duration::from_millis(300)),
        ]);
        let url = format!("{}/cover.png", server.url);
        let (sender, receiver) = std::sync::mpsc::channel();
        for _ in 0..3 {
            let sender = sender.clone();
            scratch.cache.fetch_async(&url, move |path| {
                let _ = sender.send(path);
            });
        }
        // 克隆出来的实例也共用同一份"正在下载"表。
        // A clone shares the same map of downloads in flight.
        let cloned = scratch.cache.clone();
        let sender_clone = sender.clone();
        cloned.fetch_async(&url, move |path| {
            let _ = sender_clone.send(path);
        });
        drop(sender);

        let results = collect_results(&receiver, 4);
        assert!(results.iter().all(Option::is_some), "{results:?}");
        // 四个回调，服务器只收到一个请求。
        // Four callbacks, one request at the server.
        assert_eq!(server.requests().len(), 1);
        assert_eq!(scratch.files().len(), 1);
        // 下载结束后表项要清掉：之后的请求走缓存，也不再排队。
        // The entry is gone once the download ended: later calls take the
        // cached file and are not queued any more.
        assert!(scratch.cache.lock_inflight().is_empty());
    }

    #[test]
    fn the_directory_is_private() {
        let scratch = Scratch::new();
        scratch.cache.init().unwrap();
        scratch.cache.init().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(scratch.cache.dir())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }
    }
}
