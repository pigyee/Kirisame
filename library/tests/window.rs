// SPDX-License-Identifier: AGPL-3.0-only
//! 窗口集成测试：在测试自己起的 Broadway 显示上建主窗口，走一遍添加、选元数据、批量导入、
//! 匹配和多选移除的真实流程。所有路径和数据库都在 `support::Scratch` 里，网络请求被挡在
//! 本机的拒绝端口上。
//!
//! Window integration test: builds the main window on the Broadway display
//! started by the test, then exercises the real Add Game, pick metadata,
//! Import in Bulk, match metadata and batch-remove flows. Every path and the
//! database live in `support::Scratch`, and network requests point at a local
//! port that refuses them.

#[path = "support/ui.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use adw::prelude::*;

use kirisame_library::i18n::tr;
use kirisame_library::meta::MetaEntry;
use kirisame_library::model::Game;
use kirisame_library::ui::add_game_dialog::AddGameDialog;
use kirisame_library::ui::batch_import_dialog::BatchImportDialog;
use kirisame_library::ui::match_pane::MatchPane;
use kirisame_library::ui::window::{AppWindow, BatchAction};

use support::*;

/// 测试用的元数据：不带封面，避免结果行再发网络请求。
///
/// Test metadata without a cover, so the result row makes no further network
/// request.
fn test_entry(id: &str, title: &str) -> MetaEntry {
    MetaEntry {
        id: id.to_owned(),
        title: title.to_owned(),
        localized_title: String::new(),
        cover_url: String::new(),
        cover_sexual: 0,
        description: "Metadata written by the integration test.".to_owned(),
        rating: 8.4,
        votecount: 1234,
        developer: "Kirisame Test Works".to_owned(),
        released: "2004-04-28".to_owned(),
        length_minutes: 300,
        tags: vec!["Drama".to_owned()],
    }
}

/// 按完整路径读游戏。Reads a game by its complete path.
fn game_by_path(path: &Path) -> Option<Game> {
    kirisame_library::db::with_shared(|db| db.game_by_path(&path.to_string_lossy()).ok().flatten())
        .flatten()
}

/// 等路径入库并返回那一行。Waits for a path to enter the database and returns its row.
fn wait_game(path: &Path) -> Game {
    pump_until(
        "the game is written to the database",
        Duration::from_secs(10),
        || game_by_path(path).is_some(),
    );
    game_by_path(path).expect("the game that just entered the database")
}

/// 给 `AdwAlertDialog` 发一个响应。AlertDialog 的 Rust 绑定没有直接的 `response` 方法，
/// 测试从它的公开信号走和用户按按钮相同的路径。
///
/// Sends a response to an `AdwAlertDialog`. The Rust binding has no direct
/// `response` method, so the test uses its public signal, the same path as a
/// user pressing the button.
fn respond(dialog: &adw::AlertDialog, response: &str) {
    dialog.emit_by_name::<()>("response", &[&response]);
}

#[test]
fn window_and_pages_build_from_their_templates() {
    let Prepared { scratch, headless } = prepare("window");
    if headless.is_none() {
        assert!(
            std::env::var_os("KR2_REQUIRE_DISPLAY").is_none(),
            "KR2_REQUIRE_DISPLAY is set but there is no headless display (gtk4-broadwayd is needed)"
        );
        eprintln!("skipped: no headless display, and the window test must not show a real window");
        return;
    }
    scratch.open_database();

    // 先放两张已经在库里的游戏，后面用来确认扫描会跳过它们。
    // Seed two games already in the library; the import scan must skip them.
    let mut existing = add_game(&scratch, "Existing Game", None);
    let other_existing = add_game(&scratch, "Other Existing Game", None);
    // 模拟升级前选择了旧来源，并且这个游戏已用旧编号匹配过。
    // Simulate an upgrade with the old source selected and a legacy match.
    existing.vndb_id = "tg:legacy".into();
    existing.original_name = "Old folder title".into();
    {
        let db = kirisame_library::db::lock_shared().expect("the scratch database");
        db.set_setting("meta_source", "touchgal")
            .expect("seed the old setting");
        db.update_game(&existing).expect("seed the old match");
    }

    run_ui_test("io.github.pigyee.Kirisame.WindowTest", move |app| {
        // Broadway 守护进程和临时目录要活到整个界面流程结束。
        // Keep the Broadway daemon and scratch directory alive for the
        // whole UI flow.
        let _headless = headless;
        let window = AppWindow::new(app);
        window.present();
        pump(150);
        let root = window.clone().upcast::<gtk::Widget>();

        // 三个页面都按模板建过并且能来回切换；未知名字保持原页不动。
        // All three pages were built from templates and can be switched;
        // an unknown name leaves the current page alone.
        for page in ["library", "stats", "settings", "library", "no-such-page"] {
            window.switch_page(page);
        }
        pump(100);
        let settings = find(&root, "Kr2SettingsPage").expect("the settings page");
        assert_eq!(
            find_all(&settings, "AdwComboRow").len(),
            2,
            "only theme and language are selectable"
        );
        assert_eq!(game(existing.id).as_ref(), Some(&existing));
        let old_source = kirisame_library::db::lock_shared()
            .expect("the scratch database")
            .setting("meta_source", "")
            .expect("read the old setting");
        assert_eq!(
            old_source, "touchgal",
            "the upgrade does not rewrite old settings"
        );

        // ---- 添加游戏：路径启用"直接添加"，响应后应写进数据库。 -----------
        // Add Game: choosing a path enables Add without matching, and the
        // response writes the game into the database.
        let add_path = scratch.game_dir("Added Without Metadata");
        let dialog = window.show_add_game_dialog();
        wait_dialog(&dialog);
        let add: AddGameDialog = dialog
            .extra_child()
            .expect("the Add Game content")
            .downcast()
            .expect("the Add Game content type");
        assert!(
            !dialog.is_response_enabled("skip"),
            "Add without metadata must start disabled"
        );
        add.set_path(Some(&add_path));
        assert!(
            dialog.is_response_enabled("skip"),
            "choosing a path must enable Add without metadata"
        );
        respond(&dialog, "skip");
        let added = wait_game(&add_path);
        assert_eq!(added.name, "Added Without Metadata");

        // ---- 添加游戏：点搜索结果等于选定元数据并写回。 -----------------------
        // Add Game: pressing a search result selects metadata and writes it.
        let picked_path = scratch.game_dir("Added With Metadata");
        let picked_entry = test_entry("v17", "Picked Metadata Game");
        let dialog = window.show_add_game_dialog();
        wait_dialog(&dialog);
        let add: AddGameDialog = dialog
            .extra_child()
            .expect("the Add Game content")
            .downcast()
            .expect("the Add Game content type");
        add.set_path(Some(&picked_path));
        add.show_entries(vec![picked_entry.clone()], false);
        // 结果行的按钮是内容子树里的最后一个 GtkButton；前面几个是目录、XP3、搜索。
        // The result button is the last GtkButton in the content subtree;
        // the folder, XP3 and Search buttons come before it.
        let select = find_all(add.upcast_ref::<gtk::Widget>(), "GtkButton")
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
            .last()
            .expect("the result's Select button");
        select.emit_clicked();
        let picked = wait_game(&picked_path);
        assert_eq!(picked.vndb_id, picked_entry.id);
        assert_eq!(picked.name, picked_entry.display_title());

        // ---- 批量导入：只列出两张新的路径，导入后都在库里。 ---------------
        // Import in Bulk: only two new paths are listed, and both enter the
        // library after the response.
        let import_paths: Vec<PathBuf> = ["Imported One", "Imported Two"]
            .into_iter()
            .map(|name| scratch.game_dir(name))
            .collect();
        let dialog = window.show_batch_import_dialog();
        wait_dialog(&dialog);
        let import: BatchImportDialog = dialog
            .extra_child()
            .expect("the Import in Bulk content")
            .downcast()
            .expect("the Import in Bulk content type");
        import.scan(&scratch.dir.join("games"));
        pump_until("the import scan ends", Duration::from_secs(10), || {
            !import.is_scanning()
        });
        let selected = import.selected();
        assert_eq!(selected.len(), import_paths.len());
        assert!(
            selected.iter().all(|path| import_paths.contains(path)),
            "the import list contains only the two new paths"
        );
        assert!(
            !selected
                .iter()
                .any(|path| path == Path::new(&existing.path)),
            "an existing game is skipped by the import scan"
        );
        assert!(dialog.is_response_enabled("import"));
        respond(&dialog, "import");
        let imported: Vec<Game> = import_paths.iter().map(|path| wait_game(path)).collect();

        // ---- 匹配元数据：选结果会走 apply_matched，更新原来的游戏。 --------
        // Match metadata: selecting a result goes through apply_matched and
        // updates an existing game.
        window.open_detail(&existing);
        let detail = find(&root, "Kr2DetailPage").expect("the detail page");
        let link = find(&detail, "GtkLinkButton")
            .and_then(|widget| widget.downcast::<gtk::LinkButton>().ok())
            .expect("the metadata site link");
        assert!(!link.get_visible(), "legacy ids have no site link");
        assert_eq!(game(existing.id).as_ref(), Some(&existing));
        let match_entry = test_entry("v411", "Matched Existing Game");
        let dialog = window.show_match_dialog(existing.id);
        wait_dialog(&dialog);
        let pane: MatchPane = dialog
            .extra_child()
            .expect("the Match pane")
            .downcast()
            .expect("the Match pane type");
        assert_eq!(
            pane.query(),
            existing.name,
            "the old setting no longer selects a search source"
        );
        // show_match_dialog 已经启动了被挡住的网络搜索；让这个很快返回的失败先落地，再
        // 换成测试结果。
        // show_match_dialog starts a blocked network search; let its quick
        // failure arrive before replacing the result list.
        pump(300);
        pane.show_entries(vec![match_entry.clone()], false);
        let select = find_all(pane.upcast_ref::<gtk::Widget>(), "GtkButton")
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
            .last()
            .expect("the metadata result's Select button");
        select.emit_clicked();
        pump_until(
            "matched metadata is written",
            Duration::from_secs(10),
            || game(existing.id).is_some_and(|game| game.vndb_id == match_entry.id),
        );

        assert!(
            link.get_visible(),
            "a VNDB match makes the site link visible"
        );
        assert_eq!(link.uri(), "https://vndb.org/v411");
        let nav = find(&root, "AdwNavigationView")
            .and_then(|widget| widget.downcast::<adw::NavigationView>().ok())
            .expect("the main navigation view");
        assert!(nav.pop(), "go back to the library");

        // ---- 多选：通过页面 action 全选，再确认移出游戏库。 ------------------
        // Selection: invoke the page action to select all, then confirm
        // removing every selected game from the library.
        let mut all_ids = vec![existing.id, other_existing.id, added.id, picked.id];
        all_ids.extend(imported.iter().map(|game| game.id));
        all_ids.sort_unstable();
        window.switch_page("library");
        pump_until(
            "the library page contains every imported game",
            Duration::from_secs(10),
            || find_all(&root, "Kr2GameCard").len() >= all_ids.len(),
        );
        window.set_selecting(true);
        let page = find(&root, "Kr2LibraryPage").expect("the library page");
        page.activate_action("selection.select-all", None)
            .expect("the select-all action");
        assert_eq!(window.selected_game_ids(), all_ids);
        let chosen: Vec<Game> = all_ids.iter().filter_map(|id| game(*id)).collect();
        assert_eq!(chosen.len(), all_ids.len());
        let dialog = window
            .batch_operation(chosen, BatchAction::Remove)
            .expect("removing selected games asks for confirmation");
        wait_dialog(&dialog);
        assert!(dialog.has_response("confirm"));
        respond(&dialog, "confirm");
        pump_until(
            "the selected games are removed",
            Duration::from_secs(10),
            || all_ids.iter().all(|id| !game_exists(*id)),
        );
        assert!(window.selected_game_ids().is_empty());

        // ---- 侧栏标题栏的"关于"按钮 -----------------------------------------
        // The About button in the sidebar's header bar.
        // 对话框里的名字、版本、许可证和链接都要对，而且一次只开一个。
        // The name, version, licence and links in the dialog have to be the
        // right ones, and only one dialog opens at a time.
        let button = find_all(&root, "GtkButton")
            .into_iter()
            .find(|button| {
                button.downcast_ref::<gtk::Button>().is_some_and(|button| {
                    button.icon_name().as_deref() == Some("help-about-symbolic")
                })
            })
            .expect("the About button in the sidebar's header bar")
            .downcast::<gtk::Button>()
            .unwrap();
        assert_eq!(button.tooltip_text().as_deref(), Some(tr("about").as_str()));
        button.emit_clicked();
        pump_until("the About dialog appears", Duration::from_secs(10), || {
            find(&root, "AdwAboutDialog").is_some()
        });
        let about = find(&root, "AdwAboutDialog")
            .unwrap()
            .downcast::<adw::AboutDialog>()
            .unwrap();
        wait_open(about.upcast_ref());
        pump(100);
        assert_eq!(about.application_name(), tr("app_title"));
        assert_eq!(about.version(), env!("CARGO_PKG_VERSION"));
        assert_eq!(about.license_type(), gtk::License::Agpl30);
        assert_eq!(about.developer_name(), "pigyee");
        assert_eq!(about.website(), "https://github.com/pigyee/Kirisame");
        assert_eq!(
            about.issue_url(),
            "https://github.com/pigyee/Kirisame/issues"
        );
        button.emit_clicked();
        pump(150);
        assert_eq!(find_all(&root, "AdwAboutDialog").len(), 1);
    });
}
