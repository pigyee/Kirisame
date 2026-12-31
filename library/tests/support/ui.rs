// SPDX-License-Identifier: AGPL-3.0-only
//! 界面集成测试共用的工具：
//!
//! - 把测试进程放到一个看不见的 Broadway 显示上（[`HeadlessDisplay`]）；
//! - 把控件离屏画成图（[`snapshot`]）；
//! - 挡住网络（[`block_network`]）、临时数据库和封面（[`Scratch`]）；
//! - 在应用的 activate 信号里跑测试（[`run_ui_test`]）。
//!
//! `window.rs` 和 `snapshots.rs` 用 `#[path]` 把这个文件当模块引进来（不放进
//! `support/mod.rs`，那样 WebDAV 的两个测试也要编译 GTK 的代码）。
//!
//! Helpers shared by the UI integration tests:
//!
//! - puts the test process on a Broadway display nobody can see
//!   ([`HeadlessDisplay`]);
//! - renders widgets offscreen into images ([`snapshot`]);
//! - keeps the process off the network ([`block_network`]) and provides a
//!   scratch database and covers ([`Scratch`]);
//! - runs a test inside the application's activate signal ([`run_ui_test`]).
//!
//! `window.rs` and `snapshots.rs` include this file as a module with
//! `#[path]` (it does not go into `support/mod.rs`, which would make the two
//! WebDAV tests compile GTK code).
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, glib, gsk};

/// 有没有可以用的显示。Whether a display is available.
pub fn display_available() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY", "BROADWAY_DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// 现在的显示是不是 Broadway（即 [`HeadlessDisplay`] 起来了）。只有在这种显示上，把窗口
/// 设成可见才不会真的出现在谁的屏幕上。
///
/// Whether the current display is Broadway (that is, a [`HeadlessDisplay`]
/// is up). Only on such a display does making a window visible keep it off
/// everybody's screen.
pub fn is_headless() -> bool {
    gdk::Display::default().is_some_and(|display| display.name() == "Broadway")
}

/// [`prepare`] 给出的东西：临时目录，和起得来时的无头显示。
///
/// What [`prepare`] hands out: the scratch directory and, when it could be
/// started, the headless display.
pub struct Prepared {
    /// 临时目录。The scratch directory.
    pub scratch: Scratch,
    /// 无头显示；没有 `gtk4-broadwayd` 时是 `None`，测试这时退回到系统原来的显示上。
    /// The headless display; `None` without `gtk4-broadwayd`, in which case
    /// tests fall back to the display the system offers.
    pub headless: Option<HeadlessDisplay>,
}

/// 界面测试的第一句话：建一个临时目录，把应用的数据目录（封面缓存、同步日志）指到它
/// 里面，挡住网络（见 [`block_network`]），再尽量起一个看不见的显示（见
/// [`HeadlessDisplay`]）。不这样做的话，测试会往用户真实的 `~/.local/share/kirisame/`
/// 里写东西，窗口也会弹在用户的屏幕上。
///
/// glib 只在第一次用到时读 `XDG_DATA_HOME`，GTK 只在初始化时读 `GDK_BACKEND`，环境变量
/// 也只能在还没有代码并发读它的时候改，所以这必须是测试做的第一件事，在
/// [`run_ui_test`] 之前。
///
/// The first statement of a UI test: creates a scratch directory, points the
/// application's data directory (cover cache, sync log) into it, keeps the
/// process off the network (see [`block_network`]) and, as far as possible,
/// starts a display nobody can see (see [`HeadlessDisplay`]). Without this
/// the test would write into the user's real `~/.local/share/kirisame/` and
/// pop windows up on the user's screen.
///
/// glib reads `XDG_DATA_HOME` only the first time it needs it, GTK reads
/// `GDK_BACKEND` only when it initialises, and the environment can only be
/// changed while no code reads it concurrently, so this has to be the first
/// thing a test does, before [`run_ui_test`].
pub fn prepare(tag: &str) -> Prepared {
    let scratch = Scratch::new(tag);
    // SAFETY: 测试的第一句话。这时进程里只有测试框架的主线程，它只是在等这个测试
    // 结束，不会去读环境变量。
    // SAFETY: the first statement of the test. The only other thread of the
    // process is the test harness's main thread, which just waits for this
    // test and reads no environment.
    unsafe {
        std::env::set_var("XDG_DATA_HOME", scratch.dir.join("data-home"));
    }
    block_network();
    let headless = HeadlessDisplay::start();
    if headless.is_none() {
        eprintln!("note: no headless display (gtk4-broadwayd not found or failed to start)");
    }
    Prepared { scratch, headless }
}

/// 让这个测试进程里的 HTTP 请求都出不去：把代理指到一个没人监听的本机端口上，连接
/// 一建立就被拒绝。HTTP 客户端每次发请求都重新读这几个环境变量。必须在起任何线程
/// 之前调用，见 [`prepare`]。
///
/// Keeps every HTTP request of this test process off the network: the proxy
/// is pointed at a local port nobody listens on, so each connection is
/// refused as soon as it is made. The HTTP client reads these variables
/// again for every request. Call it before any thread is started, see
/// [`prepare`].
pub fn block_network() {
    let dead = "http://127.0.0.1:9";
    // SAFETY: 只从 prepare 调用，见那里的说明。
    // SAFETY: only called from prepare; see the explanation there.
    unsafe {
        for name in [
            "ALL_PROXY",
            "all_proxy",
            "HTTPS_PROXY",
            "https_proxy",
            "HTTP_PROXY",
            "http_proxy",
        ] {
            std::env::set_var(name, dead);
        }
        // 例外名单会让某些地址绕开代理，清掉。
        // An exception list would let some addresses bypass the proxy; drop it.
        std::env::remove_var("NO_PROXY");
        std::env::remove_var("no_proxy");
    }
}

// ------------------------------------------------------------ headless

/// 一个只有本测试进程在用的 Broadway 显示：窗口只显示到 GTK 自己的 `gtk4-broadwayd` 里，
/// 不拿浏览器去连它就什么都不会出现在屏幕上，焦点也不会被抢走。GTK 只画已经映射的控件，
/// 而映射要从显示窗口开始，所以要让界面真的走一遍显示的流程，又不想打扰任何人，就得有
/// 这样一个显示。
///
/// 进程的环境变量在 [`HeadlessDisplay::start`] 里被指到这个显示上（`GDK_BACKEND`、
/// `BROADWAY_DISPLAY`），所以它必须在 GTK 初始化之前启动，见 [`prepare`]。
///
/// A Broadway display only this test process uses: windows show up in GTK's
/// own `gtk4-broadwayd` alone; unless a browser is pointed at the daemon
/// nothing reaches the screen and no focus is taken. GTK draws mapped
/// widgets only, and mapping starts with showing the window, so putting the
/// UI through a real show without disturbing anyone takes a display like
/// this one.
///
/// The environment of the process is pointed at this display in
/// [`HeadlessDisplay::start`] (`GDK_BACKEND`, `BROADWAY_DISPLAY`), so it has
/// to be started before GTK initialises, see [`prepare`].
///
/// 没有浏览器连着时，GDK 把这样的显示限成每秒一帧：它本来要等远端把一帧画完才出下
/// 一帧，没有远端就等一秒。帧时钟上的事因此都慢，libadwaita 的对话框要跳过两拍才打
/// 开，动画一帧要跨过好多步。所以测试不用固定的时间去等这些，用 [`pump_until`] 等条
/// 件成立；动画在 [`run_ui_test`] 里关掉了，开关对话框时直接跳到结束。
///
/// With no browser connected, GDK limits a display like this to one frame a
/// second: it would wait for the far end to finish a frame, and without a far
/// end it waits a second instead. Everything on the frame clock is slow in
/// consequence; a libadwaita dialog opens after two ticks, and one frame of
/// an animation covers many steps. So tests do not wait a fixed time for
/// these, they wait for the condition with [`pump_until`]; animations are
/// switched off in [`run_ui_test`], which makes opening and closing a dialog
/// jump straight to the end.
pub struct HeadlessDisplay {
    /// 守护进程；离开作用域时结束它。
    /// The daemon; it is ended when this goes out of scope.
    daemon: Child,
    /// GTK 的客户端连接的套接字文件，离开作用域时删除。
    /// The socket file GTK's client connects to; removed when this goes out
    /// of scope.
    socket: PathBuf,
}

impl HeadlessDisplay {
    /// 找到 `gtk4-broadwayd` 并启动它，把进程的环境变量指到它上面。找不到程序，或者它起
    /// 不来，返回 `None`，测试就退回到系统原来的显示上。
    ///
    /// Finds `gtk4-broadwayd`, starts it and points the environment of the
    /// process at it. Without the program, or when it does not come up,
    /// returns `None` and the tests fall back to the display the system
    /// offers.
    pub fn start() -> Option<Self> {
        let program = find_program("gtk4-broadwayd")?;
        let runtime = glib::user_runtime_dir();
        // 显示号决定套接字的名字和网页端口的号码，用进程号错开并行跑的几个测试程序；
        // 这个号用不了（比如端口被占）就试下一个。
        //
        // The display number picks the socket name and the number of the web
        // port; the process id keeps test programs that run next to each
        // other apart. When a number does not work (the port is taken, say)
        // the next one is tried.
        let first = 200 + std::process::id() % 700;
        for number in first..first + 5 {
            // GTK 的客户端连的是这个路径。
            // This is the path GTK's client connects to.
            let socket = runtime.join(format!("broadway{}.socket", number + 1));
            // 路径上已经有东西，就是别的守护进程在用这个显示号（守护进程启动时会先删掉
            // 这个路径上的文件，不能让它动别人的）。
            //
            // Something already sits at the path, so another daemon uses
            // this display number (the daemon removes whatever is at the
            // path when it starts, and must not touch somebody else's
            // socket).
            if socket.exists() {
                continue;
            }
            let Ok(mut daemon) = Command::new(&program)
                // 网页服务器只听本机回环地址，而且没有浏览器去连它。
                // The web server listens on the loopback address only, and
                // no browser ever connects to it.
                .args(["--address", "127.0.0.1", &format!(":{number}")])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            else {
                return None;
            };
            if !wait_for_daemon(&mut daemon, &socket) {
                let _ = daemon.kill();
                let _ = daemon.wait();
                continue;
            }
            // SAFETY: 只从 prepare 调用，见那里的说明。
            // SAFETY: only called from prepare; see the explanation there.
            unsafe {
                std::env::set_var("GDK_BACKEND", "broadway");
                std::env::set_var("BROADWAY_DISPLAY", format!(":{number}"));
            }
            return Some(Self { daemon, socket });
        }
        None
    }
}

impl Drop for HeadlessDisplay {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// 在 PATH 里找一个可执行文件，找不到再看两个常见的目录。
///
/// Looks for an executable on `PATH`, then in two common directories.
fn find_program(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .chain([PathBuf::from("/usr/bin"), PathBuf::from("/usr/libexec")])
        .map(|dir| dir.join(name))
        .find(|file| file.is_file())
}

/// 等守护进程在 `socket` 上开始监听，最多五秒。它中途退了，或者等够了时间，都算没起来。
///
/// Waits up to five seconds for the daemon to listen on `socket`. A daemon
/// that exits on the way, or a wait that runs out, both count as not up.
fn wait_for_daemon(daemon: &mut Child, socket: &Path) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        // 进程已经退了：这个显示号用不了。
        // The process is gone: this display number does not work.
        if !matches!(daemon.try_wait(), Ok(None)) {
            return false;
        }
        // 守护进程把套接字绑在这个路径上，文件一出现就是在听了。
        // The daemon binds its socket at this path; once the file is there
        // it is listening.
        if socket.exists() {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ------------------------------------------------------------- the app

/// 转动默认主循环，直到 `milliseconds` 毫秒过去（后台做完的事要靠它回到界面线程）。
///
/// Turns the default main loop until `milliseconds` have passed (work done
/// in the background needs it to come back to the UI thread).
pub fn pump(milliseconds: u64) {
    let deadline = Instant::now() + Duration::from_millis(milliseconds);
    while Instant::now() < deadline {
        while glib::MainContext::default().iteration(false) {}
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 转动默认主循环，直到 `condition` 成真，最多等 `timeout` 这么久；等不到就失败，报错
/// 里带上 `what`（"the Add Game dialog opens" 这样的一句话）。
///
/// 帧时钟上的事不能用固定的时间去等：无头的 Broadway 显示每秒才一帧（见
/// [`HeadlessDisplay`]），别的显示上又快得多。条件得是主循环能推进的东西。
///
/// Turns the default main loop until `condition` comes true, waiting at most
/// `timeout`; without it the test fails, and the message names `what` (a
/// phrase like "the Add Game dialog opens").
///
/// Things on the frame clock cannot be waited for with a fixed time: the
/// headless Broadway display manages one frame a second (see
/// [`HeadlessDisplay`]), other displays are far quicker. The condition has to
/// be something the main loop can bring about.
pub fn pump_until(what: &str, timeout: Duration, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "waited {timeout:?} and {what} still did not happen"
        );
        while glib::MainContext::default().iteration(false) {}
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 等窗口的帧时钟走过一帧。
///
/// GTK 在每一帧的开头校验样式。刚显示出来的控件（切过去的页面、多选模式下的勾选框）要到
/// 这时才带上主题的样式，在那之前画出来是一堆没有样式的白块。帧时钟没有待处理的阶段时
/// 不出帧，所以这里先请求一个。无头的 Broadway 显示每秒才一帧（见 [`HeadlessDisplay`]），
/// 每等一次要一到两秒：只在有新控件显示出来、接着就要画图的时候才等。
///
/// Waits for the frame clock of `widget` to run one frame.
///
/// GTK validates styles at the start of every frame. Widgets that were just
/// made visible (the page switched to, the check boxes of selection mode)
/// only carry the theme's styles from then on; drawn before that they come
/// out as unstyled white blocks. The frame clock runs no frame while no phase
/// is pending, so one is asked for first. The headless Broadway display
/// manages one frame a second (see [`HeadlessDisplay`]), so each wait takes a
/// second or two: wait only when new widgets were just shown and an image
/// follows.
pub fn wait_for_frame(widget: &gtk::Widget) {
    let Some(clock) = widget.frame_clock() else {
        return;
    };
    // 样式在 update 阶段校验，layout 阶段在它之后：layout 信号一来，样式就是新的。
    // Styles are validated in the update phase and the layout phase comes
    // after it: once the layout signal has fired, the styles are current.
    let seen = std::rc::Rc::new(std::cell::Cell::new(false));
    let handler = clock.connect_layout({
        let seen = seen.clone();
        move |_| seen.set(true)
    });
    clock.request_phase(gdk::FrameClockPhase::LAYOUT);
    pump_until(
        "the window draws a frame",
        Duration::from_secs(15),
        move || seen.get(),
    );
    clock.disconnect(handler);
}

/// 等 `AdwAlertDialog` 里面的浮动面板真的映射。对话框的 extra-child 在创建时就存在，不能
/// 用"有没有内容"判断它是否已经打开；要等子树里出现超过宿主本身的映射控件。
///
/// Waits until the floating sheet inside an `AdwAlertDialog` is really mapped.
/// The dialog's extra child exists as soon as it is created, so its presence
/// cannot tell whether the dialog is open; a mapped descendant below the host
/// can.
pub fn wait_dialog(dialog: &adw::AlertDialog) {
    wait_open(dialog.upcast_ref());
}

/// 等任意 `AdwDialog`（例如"关于"对话框）真的打开，判断方法同 [`wait_dialog`]。
///
/// Waits until any `AdwDialog` (the About dialog, for instance) is really
/// open; judged the same way as [`wait_dialog`].
pub fn wait_open(dialog: &adw::Dialog) {
    let widget = dialog.upcast_ref::<gtk::Widget>();
    pump_until("the dialog opens", Duration::from_secs(15), || {
        mapped_count(widget) > 3
    });
}

/// `widget` 的子树里映射着的控件数。The number of mapped widgets below `widget`.
fn mapped_count(widget: &gtk::Widget) -> usize {
    let mut count = usize::from(widget.is_mapped());
    let mut child = widget.first_child();
    while let Some(current) = child {
        count += mapped_count(&current);
        child = current.next_sibling();
    }
    count
}

/// 启动一个应用，在它的 activate 信号里跑 `exercise`，做完就退出。
///
/// 没有显示时跳过；设了 `KR2_REQUIRE_DISPLAY`（比如 CI 里）则必须跑成，跳过算失败，
/// 免得显示出了问题时测试什么都没做却报通过。CRITICAL 直接中止进程：模板有问题时 GTK
/// 只打一条 CRITICAL，这样测试才会失败。
///
/// Starts an application, runs `exercise` in its activate signal and quits.
///
/// Without a display the test is skipped, unless `KR2_REQUIRE_DISPLAY` is
/// set (in CI, say): then it has to run, and skipping counts as a failure,
/// so a broken display cannot turn into a test that passed by doing nothing.
/// CRITICALs abort the process: with a broken template GTK only prints a
/// CRITICAL, and this is what makes the test fail.
pub fn run_ui_test(application_id: &str, exercise: impl FnOnce(&adw::Application) + 'static) {
    let required = std::env::var_os("KR2_REQUIRE_DISPLAY").is_some();
    if !display_available() {
        assert!(
            !required,
            "KR2_REQUIRE_DISPLAY is set but no display is configured (DISPLAY, WAYLAND_DISPLAY or BROADWAY_DISPLAY)"
        );
        eprintln!("skipped: no display (set DISPLAY, WAYLAND_DISPLAY or BROADWAY_DISPLAY)");
        return;
    }
    if let Err(err) = adw::init() {
        assert!(
            !required,
            "KR2_REQUIRE_DISPLAY is set but the display cannot be opened: {err}"
        );
        eprintln!("skipped: cannot open a display: {err}");
        return;
    }
    glib::log_set_always_fatal(glib::LogLevels::LEVEL_CRITICAL);
    // 关掉动画。libadwaita 的动画在关掉动画时直接跳到结束：对话框一叫关就关上了，测试
    // 不用等动画播完（无头的显示上一秒才一帧）；用户自己关掉动画时应用走的那条同步路
    // 径也顺带测到了。
    //
    // Animations off. libadwaita animations jump to their end when animations
    // are disabled: a dialog is closed the moment it is told to, so tests need
    // not wait for an animation to play (one frame a second on the headless
    // display); the synchronous path the app takes for a user who disabled
    // animations gets covered along the way.
    if let Some(display) = gdk::Display::default() {
        gtk::Settings::for_display(&display).set_property("gtk-enable-animations", false);
    }

    let app = adw::Application::builder()
        .application_id(application_id)
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    // 窗口只能在应用启动之后创建，所以和 app.rs 一样在 activate 里做，做完就退出。
    // Windows may only be created after the application started, so this
    // happens in activate as in app.rs; the application quits right after.
    //
    // activate 只会来一次；装进 Cell 里，取出来用（信号要的是可以反复调的闭包）。
    // Activate comes once; keep it in a Cell and take it out to use it (a
    // signal wants a closure that can be called more than once).
    let exercise = std::cell::Cell::new(Some(exercise));
    app.connect_activate(move |app| {
        if let Some(exercise) = exercise.take() {
            exercise(app);
        }
        app.quit();
    });
    // 用空的参数列表启动：不然测试程序自己的参数（比如 cargo test -- --nocapture 的
    // --nocapture）会被应用当成它的命令行选项而报错退出。处理完 activate（里面已经
    // 调了 quit）就会返回。
    //
    // Started with an empty argument list: otherwise the test binary's own
    // arguments (the --nocapture of `cargo test -- --nocapture`, say) would
    // be taken as the application's options and make it exit with an error.
    // run_with_args returns once activate has been handled (which already
    // called quit).
    let code = app.run_with_args::<&str>(&[]);
    assert_eq!(code, glib::ExitCode::SUCCESS);
}

// ------------------------------------------------------------ scratch data

/// 一个测试独占的临时目录，离开作用域时删除。数据库、封面文件、当作游戏的目录都放在
/// 这里，所以测试不碰任何真实数据。
///
/// A temporary directory owned by one test, removed when it goes out of
/// scope. The database, cover files and the folders standing in for games
/// all live here, so no real data is touched.
pub struct Scratch {
    /// 临时目录本身。The temporary directory itself.
    pub dir: PathBuf,
}

impl Scratch {
    /// 建一个以 `tag` 命名的临时目录，上一次运行留下的同名目录先删掉。
    ///
    /// Creates the temporary directory called `tag`; a leftover of an
    /// earlier run with that name is removed first.
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("kirisame-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the scratch directory");
        Self { dir }
    }

    /// 把进程共用的数据库指向这里面的一个新文件。一个进程只能开一次。
    ///
    /// Points the process-wide database at a new file in here. It can be
    /// opened once per process.
    pub fn open_database(&self) {
        std::fs::create_dir_all(self.dir.join("data")).expect("create the data directory");
        kirisame_library::db::init_shared(self.dir.join("data").join("library.db"))
            .expect("open the scratch database");
    }

    /// 在 `games/<name>` 下建一个当作游戏的目录（里面放一个启动脚本），返回它的路径。
    ///
    /// Creates the folder `games/<name>` standing in for a game (with a
    /// start script inside) and returns its path.
    pub fn game_dir(&self, name: &str) -> PathBuf {
        let dir = self.dir.join("games").join(name);
        std::fs::create_dir_all(&dir).expect("create the game folder");
        std::fs::write(dir.join("startup.tjs"), b"").expect("write the start script");
        dir
    }

    /// 按 `size` 写一张纯色 PNG 当封面，返回它的路径。`shade` 决定颜色深浅。
    ///
    /// Writes a plain PNG of the given `size` and returns its path. `shade`
    /// varies the colour so the covers can be told apart.
    pub fn cover(&self, name: &str, size: (i32, i32), shade: u8) -> PathBuf {
        let path = self.dir.join("covers").join(format!("{name}.png"));
        std::fs::create_dir_all(path.parent().expect("the covers folder"))
            .expect("create the covers folder");
        write_png(&path, size, shade);
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// 按指定尺寸写纯色 PNG。Writes a plain PNG at the given size.
fn write_png(path: &Path, (width, height): (i32, i32), shade: u8) {
    let pixbuf = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, width, height)
        .expect("a pixbuf");
    pixbuf.fill((u32::from(shade) << 16) | 0x5b3a);
    pixbuf
        .savev(path.to_str().expect("a UTF-8 path"), "png", &[])
        .expect("write the PNG");
}

/// 往窗口的封面缓存里放一张图，让 `url` 看起来早就下载过：之后按这个地址取封面直接
/// 命中缓存，不联网。
///
/// Puts an image into the cover cache of the window, so that `url` looks as
/// if it had been downloaded long ago: fetching that cover afterwards comes
/// straight from the cache and stays off the network.
pub fn seed_cover(covers: &kirisame_library::cover::CoverCache, url: &str, shade: u8) {
    let path = covers.path_for(url).expect("a cache path for the cover");
    std::fs::create_dir_all(path.parent().expect("the cache folder"))
        .expect("create the cache folder");
    write_png(&path, (64, 96), shade);
}

/// 往打开着的数据库里加一个游戏：名字是 `name`，路径是 `scratch` 里对应的游戏目录，
/// 有 `cover` 时带上封面。返回入库后的那一行（编号是数据库给的）。
///
/// Adds a game to the open database: named `name`, with the matching game
/// folder in `scratch` as its path, and the cover when there is one.
/// Returns the row as stored (the id is the database's).
pub fn add_game(
    scratch: &Scratch,
    name: &str,
    cover: Option<&Path>,
) -> kirisame_library::model::Game {
    let db = kirisame_library::db::lock_shared().expect("the scratch database");
    let id = db
        .add_game(&kirisame_library::model::Game {
            path: scratch.game_dir(name).to_string_lossy().into_owned(),
            name: name.to_owned(),
            cover_path: cover
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            rating: 7.5,
            total_seconds: 4500,
            ..Default::default()
        })
        .expect("add the game");
    db.game_by_id(id)
        .expect("read the game back")
        .expect("the game just added")
}

/// 数据库里的这个游戏。The game `id` as stored in the database.
pub fn game(id: i64) -> Option<kirisame_library::model::Game> {
    let db = kirisame_library::db::lock_shared().expect("the scratch database");
    db.game_by_id(id).expect("read a game")
}

/// 数据库里有没有这个编号的游戏。Whether the database holds the game `id`.
pub fn game_exists(id: i64) -> bool {
    game(id).is_some()
}

// ------------------------------------------------------------- offscreen

/// 按类型名在 `widget` 的子树里找第一个控件，深度优先。类型名就是 GType 的名字，比如
/// 模板里的 `Kr2LibraryPage`；拿不到模块的类型时（crate 私有的页面）靠它找。
///
/// Finds the first widget of a type below `widget`, depth first. The type
/// name is the GType name, `Kr2LibraryPage` for a template, say; it is how
/// to find a page whose module is private to the crate.
pub fn find(widget: &gtk::Widget, type_name: &str) -> Option<gtk::Widget> {
    if widget.type_().name() == type_name {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = find(&current, type_name) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

/// `widget` 的子树里类型名为 `type_name` 的全部控件，按显示顺序。
///
/// Every widget below `widget` whose type name is `type_name`, in display
/// order.
pub fn find_all(widget: &gtk::Widget, type_name: &str) -> Vec<gtk::Widget> {
    let mut found = Vec::new();
    if widget.type_().name() == type_name {
        found.push(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        found.extend(find_all(&current, type_name));
        child = current.next_sibling();
    }
    found
}

/// 调控件自己的 snapshot 虚函数，把结果收进一个新的 GtkSnapshot。Rust 绑定里没有
/// `gtk_widget_snapshot()` 的对应物，所以直接走 FFI。
///
/// Calls the widget's own snapshot vfunc into a fresh GtkSnapshot. The Rust
/// bindings have no counterpart of `gtk_widget_snapshot()`, hence the FFI.
fn snapshot_node(widget: &gtk::Widget) -> Option<gsk::RenderNode> {
    use glib::translate::{IntoGlib, ToGlibPtr};

    let snapshot = gtk::Snapshot::new();
    unsafe {
        let class = glib::gobject_ffi::g_type_class_ref(widget.type_().into_glib())
            as *mut gtk::ffi::GtkWidgetClass;
        if let Some(render) = (*class).snapshot {
            render(widget.to_glib_none().0, snapshot.to_glib_none().0);
        }
        glib::gobject_ffi::g_type_class_unref(class.cast());
    }
    snapshot.to_node()
}

/// 把 `widget` 按 `width` × `height` 离屏画成一张图。
///
/// GTK 只画已经映射的控件，而映射要从显示窗口开始，所以这里把从主窗口往下的每一层
/// 都设成可见并 realize，也就是真的把窗口显示出来。窗口只会出现在 [`HeadlessDisplay`]
/// 的 `broadwayd` 里，屏幕上什么都没有；不在那种显示上时直接失败，绝不把窗口弹到
/// 用户的屏幕上。之后按给定的尺寸分配空间，把控件树画成渲染节点，再用 Cairo 渲染器
/// 画成纹理。样式表照常生效，画出来的图带主题。
///
/// Renders `widget` offscreen at `width` × `height`.
///
/// GTK draws mapped widgets only, and mapping starts with showing the
/// window, so every level from the main window down is made visible and
/// realized here, which really shows the window. The window only appears in
/// the `broadwayd` of a [`HeadlessDisplay`] and nothing shows on any
/// screen; on another kind of display this fails instead of ever popping a
/// window up on the user's screen. The given size is then allocated, the
/// widget tree is drawn into a render node and a Cairo renderer turns that
/// into a texture. The style sheet applies as usual, so the image comes out
/// themed.
pub fn snapshot(widget: &gtk::Widget, width: i32, height: i32) -> gdk::Texture {
    assert!(
        is_headless(),
        "snapshots show the window, so they need the headless display of prepare()"
    );
    let mut chain = Vec::new();
    let mut current = Some(widget.clone());
    while let Some(ancestor) = current {
        chain.push(ancestor.clone());
        current = ancestor.parent();
    }
    chain.reverse();
    for ancestor in &chain {
        ancestor.set_visible(true);
        gtk::prelude::WidgetExt::realize(ancestor);
    }
    // 先让已经排上队的事落定，再把空间分配到稳定为止。之后直到画图都不再转主循环，否则
    // 帧时钟会按显示表面的大小把窗口重新分配一遍，画出来的就不是要的尺寸了。
    //
    // Let what is already queued land first, then allocate until the layout
    // settles. The main loop is not turned again between allocating and
    // drawing, or the frame clock would reallocate the window at the size of
    // its surface, and the picture would not have the size asked for.
    while glib::MainContext::default().iteration(false) {}
    settle(widget, width, height);
    let node = snapshot_node(widget).expect("the widget drew a render node");
    let renderer = gsk::CairoRenderer::new();
    renderer
        .realize(None::<&gdk::Surface>)
        .expect("realize the renderer");
    let viewport = gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
    let texture = renderer.render_texture(&node, Some(&viewport));
    renderer.unrealize();
    texture
}

/// 反复给 `widget` 分配 `width` × `height`，直到整棵子树的尺寸不再变化。
///
/// 分配一次空间会让子控件改主意：游戏库页按分到的宽度改列数，网格的最小宽度跟着变，接着
/// 就要上层的容器重新分配一遍。所以每一遍分配之前先转一下主循环，把控件排进去的事做完
/// （重新分配的请求就在其中），然后量一次、请求分配、分配；有一遍分配完子树的尺寸和分
/// 配前一样，布局就稳定了。
///
/// Gives `widget` `width` × `height` over and over until the sizes in the
/// whole subtree stop changing.
///
/// Allocating makes children change their mind: the library page sets its
/// column count from the width it got, the minimum width of the grid changes
/// with it, and the containers above have to allocate all over again. So
/// before every pass the main loop is turned once, to finish what widgets
/// queued there (the request for a new allocation among it), then the widget
/// is measured, asked to allocate and allocated; once a pass leaves the sizes
/// of the subtree as they were, the layout has settled.
fn settle(widget: &gtk::Widget, width: i32, height: i32) {
    let mut before = sizes(widget);
    for _ in 0..8 {
        // 上一遍分配时控件排到主循环里的事（游戏库页回到主循环后才请求重新分配）。
        // What widgets queued on the main loop during the previous pass (the
        // library page asks for its new allocation only once back there).
        while glib::MainContext::default().iteration(false) {}
        let _ = widget.measure(gtk::Orientation::Horizontal, height);
        let _ = widget.measure(gtk::Orientation::Vertical, width);
        widget.queue_allocate();
        widget.allocate(width, height, -1, None);
        let after = sizes(widget);
        if after == before {
            return;
        }
        before = after;
    }
}

/// `widget` 的子树里每个控件的尺寸，按遍历的顺序。只用来比较前后有没有变。
///
/// The size of every widget in the subtree of `widget`, in traversal order.
/// Only used to tell whether anything changed.
fn sizes(widget: &gtk::Widget) -> Vec<(i32, i32)> {
    let mut found = vec![(widget.width(), widget.height())];
    let mut child = widget.first_child();
    while let Some(current) = child {
        found.extend(sizes(&current));
        child = current.next_sibling();
    }
    found
}

/// [`snapshot`] 的另一种尺寸：宽度给定，高度取控件按这个宽度量出来的自然高度。对话框
/// 用它，对话框的高度本来就看内容。
///
/// [`snapshot`] with the other kind of size: the width is given and the
/// height is what the widget reports as its natural height at that width.
/// Dialogs use it; the height of a dialog follows its content.
pub fn snapshot_natural(widget: &gtk::Widget, width: i32) -> gdk::Texture {
    let (_, natural, _, _) = widget.measure(gtk::Orientation::Vertical, width);
    snapshot(widget, width, natural)
}

/// 设了 `KR2_SNAPSHOT_DIR` 时把 `texture` 存成里面的 `name`.png，给人看；没设时什么都不
/// 做。测试本身不比对这些图，它们是用来目视检查布局的。
///
/// With `KR2_SNAPSHOT_DIR` set, saves `texture` as `name`.png in that
/// directory, to be looked at; does nothing without it. The tests do not
/// compare these images themselves; they are for checking the layout by eye.
pub fn save_snapshot(texture: &gdk::Texture, name: &str) {
    let Some(dir) = std::env::var_os("KR2_SNAPSHOT_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create the snapshot directory");
    let path = dir.join(format!("{name}.png"));
    texture
        .save_to_png(path.to_str().expect("a UTF-8 path"))
        .expect("save the PNG");
    eprintln!("snapshot: {}", path.display());
}

/// 读出一张图的像素，每像素四个字节（红、绿、蓝、透明度），返回（字节，每行的字节数）。
///
/// Reads the pixels of an image, four bytes each (red, green, blue, alpha),
/// and returns (bytes, bytes per row).
pub fn pixels(texture: &gdk::Texture) -> (glib::Bytes, usize) {
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    downloader.download_bytes()
}

/// 图是不是只有一种颜色（连字都没有）。控件其实没画出来时就是这样。
///
/// Whether the image is one flat colour, without as much as a line of text.
/// That is what an image looks like when the widget did not really draw.
pub fn is_blank(texture: &gdk::Texture) -> bool {
    let (bytes, stride) = pixels(texture);
    let row_bytes = texture.width() as usize * 4;
    let Some(first) = bytes.get(..4) else {
        return true;
    };
    (0..texture.height() as usize).all(|y| {
        let row = &bytes[y * stride..y * stride + row_bytes];
        row.as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel.as_slice() == first)
    })
}

/// 两张同样大小的图里，颜色不一样的像素占多少（0 到 1）。
///
/// The fraction (0 to 1) of pixels in which two images of the same size
/// differ in colour.
pub fn changed_fraction(before: &gdk::Texture, after: &gdk::Texture) -> f64 {
    assert_eq!(before.width(), after.width(), "the images differ in width");
    assert_eq!(
        before.height(),
        after.height(),
        "the images differ in height"
    );
    let (old, old_stride) = pixels(before);
    let (new, new_stride) = pixels(after);
    let count = (before.width() * before.height()) as usize;
    let changed = (0..before.height() as usize)
        .map(|y| &old[y * old_stride..y * old_stride + before.width() as usize * 4])
        .zip(
            (0..after.height() as usize)
                .map(|y| &new[y * new_stride..y * new_stride + after.width() as usize * 4]),
        )
        .map(|(old_row, new_row)| {
            old_row
                .as_chunks::<4>()
                .0
                .iter()
                .zip(new_row.as_chunks::<4>().0.iter())
                .filter(|(old, new)| old != new)
                .count()
        })
        .sum::<usize>();
    changed as f64 / count as f64
}
