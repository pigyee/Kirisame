// SPDX-License-Identifier: AGPL-3.0-only
//! 窗口冒烟测试：真的按模板把主窗口和三个页面建出来、切一遍页面、打开一个详情页，
//! 再转几圈主循环。
//!
//! 模板文件里的问题（`id` 和字段对不上、属性名写错、控件放错了位置）单元测试发现
//! 不了：要到控件真正被创建时才暴露，而且多半只是往 stderr 打一条 CRITICAL。所以
//! 这里让 CRITICAL 直接中止进程，任何一个模板有问题，这个测试就失败。
//!
//! 窗口的创建顺序和真正的启动一样（在应用的 activate 信号里，见 `app.rs`），只是从不
//! present，所以不会显示出来。需要一个能连上的显示（X11、Wayland 或 Broadway）；没有
//! 显示的环境（比如 CI 的容器）里跳过。数据库是一个临时目录里的临时文件（前半段
//! 还没打开，所有查询都按"没有数据"处理），测试因此不碰任何真实数据。
//!
//! Window smoke test: builds the main window and its three pages for real
//! from the templates, switches through the pages, opens one detail page and
//! turns the main loop a few times.
//!
//! Problems in the templates (an `id` without its field, a misspelled
//! property, a widget in the wrong place) cannot be caught by unit tests:
//! they only show when the widgets are actually created, and most of them
//! just print a CRITICAL to stderr. CRITICALs therefore abort the process
//! here, so any template problem fails this test.
//!
//! The window is created in the same order as a real start-up (in the
//! application's activate signal, see `app.rs`) but never presented, so
//! nothing shows on screen. A display is needed (X11, Wayland or Broadway);
//! without one (a CI container, say) the test is skipped. The database is a
//! scratch file in a scratch directory (not initialised for the first half,
//! where every query means "no data"), so nothing real is touched.

use std::path::Path;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gio, glib};

use kirisame_library::model::Game;
use kirisame_library::sync::Direction;
use kirisame_library::ui::window::AppWindow;

/// 有没有可以用的显示。Whether a display is available.
fn display_available() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY", "BROADWAY_DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// 写一张 64×96 的 PNG 当封面。Writes a 64×96 PNG to use as a cover.
fn write_cover(path: &Path) {
    let pixbuf =
        gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, 64, 96).expect("a pixbuf");
    pixbuf
        .savev(path.to_str().expect("a UTF-8 path"), "png", &[])
        .expect("write the PNG");
}

/// 转动默认主循环，直到 `milliseconds` 毫秒过去（后台加载的封面要靠它回到界面线程）。
///
/// Turns the default main loop until `milliseconds` have passed (a cover
/// loaded in the background needs it to come back to the UI thread).
fn pump(milliseconds: u64) {
    let deadline = Instant::now() + Duration::from_millis(milliseconds);
    while Instant::now() < deadline {
        while glib::MainContext::default().iteration(false) {}
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 把窗口和各页面走一遍。在应用的 activate 信号里调用。
///
/// Walks through the window and its pages. Called from the application's
/// activate signal.
fn exercise(app: &adw::Application) {
    // 全局样式表要能解析。解析错误在运行时只是一条打印，所以在这里数一遍。
    // The global style sheet has to parse. A parse error is only printed at
    // run time, so it is counted here.
    let parse_errors = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let counted = parse_errors.clone();
    let provider = gtk::CssProvider::new();
    provider.connect_parsing_error(move |_, _, error| {
        counted.set(counted.get() + 1);
        eprintln!("the global CSS does not parse: {}", error.message());
    });
    provider.load_from_string(kirisame_library::app::GLOBAL_CSS);
    assert_eq!(parse_errors.get(), 0, "the global CSS has parse errors");

    let window = AppWindow::new(app);

    // 三个主页面各显示一次（统计、设置在这时才读数据），再回到游戏库；不认识的页面名
    // 什么都不做。
    // Each main page is shown once (stats and settings read their data then),
    // back to the library; an unknown page name does nothing.
    for page in ["library", "stats", "settings", "library", "no-such-page"] {
        window.switch_page(page);
    }

    // 一个资料齐全的游戏：详情页的每一行都要填到。
    // A game with every field filled in: every line of the detail page gets
    // content.
    let scratch = std::env::temp_dir().join(format!("kirisame-window-test-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).expect("create the scratch directory");
    let cover = scratch.join("cover.png");
    write_cover(&cover);
    let game = Game {
        id: 42,
        path: "/nowhere/start.xp3".to_owned(),
        name: "Saya no Uta".to_owned(),
        original_name: "saya".to_owned(),
        vndb_id: "v17".to_owned(),
        cover_path: cover.to_string_lossy().into_owned(),
        description: "A description long enough to wrap onto a second line in the frame."
            .to_owned(),
        rating: 8.46,
        votecount: 2000,
        developer: "Nitroplus".to_owned(),
        released: "2004-04-28".to_owned(),
        length_minutes: 300,
        tags_json: "[\"Drama\",\"Nakige\"]".to_owned(),
        last_played: 1_700_000_000,
        total_seconds: 4500,
        ..Default::default()
    };
    // 再打开一次同一个游戏：导航栈里已经有了，应该回到那一页，不叠第二层。
    // Opening the same game again: the page is already on the stack and
    // should be returned to instead of stacking a second one.
    window.open_detail(&game);
    window.open_detail(&game);

    // 这些动作在数据库没打开时都要安静地什么都不做，不能出错。
    // Without a database each of these must quietly do nothing and not fail.
    window.sync_saves(&game, Direction::Upload);
    window.test_webdav();
    window.refresh_all_metadata();
    window.refresh_vndb_entries();
    window.check_missing_games();
    window.remove_game(game.id);
    window.refresh_library();
    window.refresh_stats();

    // 等后台的封面加载回来。Wait for the cover loaded in the background.
    pump(400);

    assert!(!window.is_running(game.id));
    assert!(window.running_ids().is_empty());
    assert_eq!(window.current_seconds(game.id), 0);
    assert!(
        window.covers().dir().ends_with("covers"),
        "{}",
        window.covers().dir().display()
    );

    // ---- 启动检查：路径不在了的游戏 ---------------------------------------
    // Start-up check: games whose path is gone.
    //
    // 打开一个临时数据库，放一个路径还在的游戏和两个路径不在的（编号都用入库后
    // 返回的）。
    // Open a scratch database with one game that is still there and two
    // whose path is gone (all with the ids returned when added).
    std::fs::create_dir_all(scratch.join("data")).expect("create the data directory");
    kirisame_library::db::init_shared(scratch.join("data").join("library.db"))
        .expect("open a scratch database");
    // add_game 不看传入的编号，行用的是自增编号，所以要用它返回的那个。
    // add_game ignores the id passed in; rows get auto-incremented ids, so
    // the returned ones are the ones to use.
    let (present_id, gone_id, lost_id) = {
        let db = kirisame_library::db::lock_shared().expect("the scratch database");
        let present = db
            .add_game(&Game {
                path: scratch.to_string_lossy().into_owned(),
                name: "Still here".to_owned(),
                ..Default::default()
            })
            .expect("add a game that still exists");
        let mut gone = Game {
            path: "/nowhere/gone".to_owned(),
            name: "Gone".to_owned(),
            ..Default::default()
        };
        gone.id = db.add_game(&gone).expect("add a game that is gone");
        let mut lost = Game {
            path: "/nowhere/lost".to_owned(),
            name: "Lost".to_owned(),
            ..Default::default()
        };
        lost.id = db.add_game(&lost).expect("add another game that is gone");
        (present, gone, lost)
    };
    let exists = |id: i64| {
        kirisame_library::db::lock_shared()
            .and_then(|db| db.game_by_id(id).ok().flatten())
            .is_some()
    };
    assert!(exists(present_id) && exists(gone_id.id) && exists(lost_id.id));

    // 选"保留"：什么都不动。Choosing "Keep" changes nothing.
    let dialog = window.show_missing_games_dialog(vec![gone_id.clone()]);
    pump(50);
    assert!(dialog.has_response("keep") && dialog.has_response("remove"));
    // 绑定里没有 adw_alert_dialog_response 的对应方法，直接发 "response" 信号。
    // The bindings have no counterpart of adw_alert_dialog_response; emit
    // the "response" signal directly.
    dialog.emit_by_name::<()>("response", &[&"keep"]);
    pump(50);
    assert!(
        exists(present_id) && exists(gone_id.id) && exists(lost_id.id),
        "keeping must not remove anything"
    );

    // 选"从游戏库移除"：列出的游戏被移出，没列到的和路径还在的不受影响。
    // Choosing "Remove from library": the listed games are gone, the others
    // are untouched.
    let dialog = window.show_missing_games_dialog(vec![lost_id.clone()]);
    pump(50);
    dialog.emit_by_name::<()>("response", &[&"remove"]);
    pump(50);
    assert!(
        !exists(lost_id.id),
        "the listed missing game must be removed"
    );
    assert!(
        exists(gone_id.id),
        "a missing game that was not listed must stay"
    );
    assert!(exists(present_id), "the game that still exists must stay");

    // 整个启动检查走一遍：还有一个路径不在的游戏，所以会弹出对话框；这里不回答它，
    // 只确认检查本身和弹对话框都不出错（对话框不在控件树里，测试拿不到它）。
    // The whole start-up check: one game is still missing, so a dialog is
    // shown. It is not answered here; this only checks that the check and
    // showing the dialog do not fail (a dialog is not in the widget tree, so
    // the test cannot get hold of this one).
    window.check_missing_games();
    pump(200);

    std::fs::remove_dir_all(&scratch).expect("remove the scratch directory");
}

#[test]
fn window_and_pages_build_from_their_templates() {
    // 平时打不开显示就跳过；设了 KR2_REQUIRE_DISPLAY（比如 CI 里）则必须跑成，跳过算
    // 失败，免得显示出了问题时测试什么都没做却报通过。
    //
    // Without a display the test is skipped, unless KR2_REQUIRE_DISPLAY is
    // set (in CI, say): then it has to run, and skipping counts as a failure,
    // so a broken display cannot turn into a test that passed by doing
    // nothing.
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
    // 模板有问题时 GTK 只打一条 CRITICAL；让它直接中止进程，测试才会失败。
    // With a broken template GTK only prints a CRITICAL; aborting on it is
    // what makes the test fail.
    glib::log_set_always_fatal(glib::LogLevels::LEVEL_CRITICAL);

    let app = adw::Application::builder()
        .application_id("io.github.pigyee.Kirisame.TemplateTest")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    // 窗口只能在应用启动之后创建，所以和 app.rs 一样在 activate 里做，做完就退出。
    // Windows may only be created after the application started, so this
    // happens in activate as in app.rs; the application quits right after.
    app.connect_activate(|app| {
        exercise(app);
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
