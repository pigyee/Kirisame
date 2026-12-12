// SPDX-License-Identifier: AGPL-3.0-only
//! 应用对象与启动流程，对应 C++ 版的 `main.cpp`。
//!
//! 启动分两步：先准备数据（建目录、打开数据库、收尾上次崩溃留下的游玩记录、套用
//! 主题），任何一步失败都直接以退出码 1 结束并把原因打到 stderr；然后创建
//! `AdwApplication`，在它的 "activate" 信号里建窗口并进入主循环。
//!
//! Application object and start-up sequence; the counterpart of `main.cpp` in
//! the C++ version.
//!
//! Start-up happens in two steps. First the data is prepared (create the
//! directories, open the database, close the sessions left open by an earlier
//! crash, apply the theme); if any step fails the program exits with code 1 and
//! prints the reason to stderr. Then the `AdwApplication` is created, the
//! window is built in its "activate" signal and the main loop runs.

use gtk::glib;

use adw::prelude::*;

use crate::{db, paths, settings, ui::window::AppWindow};

/// 应用标识。Flatpak 清单里的 app-id 必须与它一致。
/// Application id; the app-id of the Flatpak manifest must match it.
pub const APP_ID: &str = "io.github.pigyee.Kirisame";

/// 全局样式：游戏卡片上"运行中"状态的小绿点。
/// Global CSS: the small green dot marking a running game on its card.
const RUNNING_DOT_CSS: &str = ".kr2-running-dot { color: #2ec27e; font-size: 9px; }";

/// 程序入口调用的函数，返回进程退出码。
/// Called by `main`; returns the exit code of the process.
pub fn run() -> glib::ExitCode {
    // libadwaita 的任何功能都要先初始化，下面套用主题时用到的 StyleManager 也包括在内。
    // 创建 AdwApplication 时会自动初始化，但那发生在 prepare_data 之后，所以这里显式调用。
    //
    // Everything in libadwaita needs this first, the StyleManager used when
    // the theme is applied below included. Creating the AdwApplication would
    // initialize it too, but that happens after prepare_data, hence the
    // explicit call.
    if let Err(err) = adw::init() {
        eprintln!("Kirisame-Library: cannot initialize libadwaita: {err}");
        return glib::ExitCode::FAILURE;
    }
    if let Err(reason) = prepare_data() {
        eprintln!("Kirisame-Library: init failed: {reason}");
        return glib::ExitCode::FAILURE;
    }

    // NON_UNIQUE：每次启动都是一个独立进程，不与已经运行的实例通信（与 C++ 版一致）。
    // NON_UNIQUE: every launch is its own process and does not talk to an
    // already running instance (same as the C++ version).
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    add_actions(&app);
    app.connect_activate(on_activate);
    app.run()
}

/// 准备数据目录和数据库，并把主题设置套用上去。
/// Prepares the data directory and the database and applies the theme.
fn prepare_data() -> Result<(), String> {
    paths::prepare_data_dir().map_err(|err| format!("cannot create data directory: {err}"))?;
    db::init_shared(paths::database_path())
        .map_err(|err| format!("cannot open database: {err}"))?;
    let db = db::lock_shared().expect("the database was just initialized");

    // 上次异常退出时留在"进行中"的游玩记录在这里收尾。
    // Sessions left "running" by an earlier crash are closed here.
    db.close_orphan_sessions()
        .map_err(|err| format!("cannot close orphan sessions: {err}"))?;
    settings::apply_theme(&db);
    Ok(())
}

/// 注册应用级动作。目前只有提示条上的"查看日志"用到的这一个。
/// Registers the application-wide actions. There is only one so far, used by
/// the "view log" button of a toast.
fn add_actions(app: &adw::Application) {
    let open_log = gio::SimpleAction::new("open-sync-log", None);
    open_log.connect_activate(|_, _| open_sync_log());
    app.add_action(&open_log);
}

/// "activate"：创建主窗口并显示。
/// "activate": creates the main window and shows it.
fn on_activate(app: &adw::Application) {
    install_css();
    // 同一进程里再次 activate 时复用已有的窗口。
    // A repeated activate within the same process reuses the existing window.
    let window = app
        .active_window()
        .and_then(|window| window.downcast::<AppWindow>().ok())
        .unwrap_or_else(|| AppWindow::new(app));
    window.present();
}

/// 用默认程序打开存档同步日志。日志还不存在时先建一个空文件。
/// Opens the save sync log with the default application, creating an empty
/// file first when there is none yet.
fn open_sync_log() {
    let path = paths::sync_log_path();
    let created = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path);
    if let Err(err) = created {
        eprintln!("Kirisame-Library: cannot create {}: {err}", path.display());
        return;
    }
    let opened = glib::filename_to_uri(&path, None).and_then(|uri| {
        gio::AppInfo::launch_default_for_uri(uri.as_str(), None::<&gio::AppLaunchContext>)
    });
    if let Err(err) = opened {
        eprintln!("Kirisame-Library: open sync log: {}", err.message());
    }
}

/// 安装全局 CSS。样式表被 GTK 持有，函数返回后依然有效。
/// Installs the global CSS. GTK keeps the style provider alive after this
/// function returns.
fn install_css() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(RUNNING_DOT_CSS);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}
