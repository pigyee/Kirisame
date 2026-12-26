// SPDX-License-Identifier: AGPL-3.0-only
//! 界面离屏截图：把各页面、多选模式和各个对话框画成图，确认它们真的画出来了、内容区撑满
//! 了页面、对话框确实盖在窗口上，并且不出 CRITICAL。窗口只显示在测试自己起的 Broadway
//! 显示里，屏幕上什么都不会出现。
//!
//! 图本身不比对。设了 `KR2_SNAPSHOT_DIR` 时存成里面的 PNG，用来目视检查布局：
//!
//! ```text
//! KR2_SNAPSHOT_DIR=/tmp/kr2-snaps cargo test --test snapshots
//! ```
//!
//! 单元测试只把模板当文本看；布局上的问题（漏了 `vexpand` 的页面、放错了位置的控件）
//! 要到控件真的被创建、分配空间、画出来的时候才暴露。这里把这几步真的走一遍。对话框要
//! 等帧时钟才打开，无头的 Broadway 显示每秒才一帧，所以每弹一个都要等上一两秒。没有
//! `gtk4-broadwayd` 时跳过（见 `support/ui.rs`）。
//!
//! Offscreen snapshots of the UI: draws every page, selection mode and every
//! dialog into images and checks that they really draw, that the content area
//! fills its page, that a dialog really lies over the window, and that no
//! CRITICAL is raised. The window only shows on the Broadway display the test
//! starts itself; nothing appears on any screen.
//!
//! The images themselves are not compared. With `KR2_SNAPSHOT_DIR` set they
//! are saved as PNGs in that directory, for checking the layout by eye:
//!
//! ```text
//! KR2_SNAPSHOT_DIR=/tmp/kr2-snaps cargo test --test snapshots
//! ```
//!
//! Unit tests only read the templates as text; layout problems (a page
//! without `vexpand`, a widget in the wrong place) only show once the
//! widgets are really created, allocated and drawn. That is what happens
//! here. A dialog only opens after a couple of frame clock ticks, and the
//! headless Broadway display manages one frame a second, so each one takes a
//! second or two. Without `gtk4-broadwayd` the test is skipped (see
//! `support/ui.rs`).

#[path = "support/ui.rs"]
mod support;

use std::time::Duration;

use adw::prelude::*;
use gtk::gdk;

use kirisame_library::meta::MetaEntry;
use kirisame_library::model::Game;
use kirisame_library::ui::add_game_dialog::AddGameDialog;
use kirisame_library::ui::batch_import_dialog::BatchImportDialog;
use kirisame_library::ui::game_card::GameCard;
use kirisame_library::ui::match_pane::MatchPane;
use kirisame_library::ui::window::AppWindow;
use kirisame_library::ui::window::BatchAction;

use support::*;

/// 窗口级截图的尺寸，也用作无头窗口的最小尺寸。
/// Size of window-level snapshots and minimum size of the headless window.
const WINDOW_SIZE: (i32, i32) = (1280, 760);

/// 一组假的搜索结果：两个标题、发售日、开发商都齐全，封面地址各不相同。
///
/// A batch of fake search results: two titles, a release date and a
/// developer each, with a different cover URL apiece.
fn search_results() -> Vec<MetaEntry> {
    [
        ("v17", "沙耶の唄", "Saya no Uta", "Nitroplus", "a"),
        ("v411", "CLANNAD", "Clannad", "Key", "b"),
        ("v2158", "STEINS;GATE", "Steins;Gate", "5pb.", "c"),
        (
            "v2864",
            "Fate/stay night",
            "Fate/stay night",
            "TYPE-MOON",
            "d",
        ),
        (
            "v2496",
            "Ever17 -the out of infinity-",
            "Ever17",
            "KID",
            "e",
        ),
    ]
    .into_iter()
    .enumerate()
    .map(
        |(index, (id, title, localized, developer, cover))| MetaEntry {
            id: (*id).to_owned(),
            title: (*title).to_owned(),
            localized_title: (*localized).to_owned(),
            cover_url: format!("https://covers.example.invalid/{cover}.jpg"),
            cover_sexual: 0,
            description: String::new(),
            rating: 8.7 - index as f64 * 0.21,
            votecount: 9000 - index as i32 * 700,
            developer: (*developer).to_owned(),
            released: format!("200{}-0{}-1{}", 4 + index, 1 + index, index),
            length_minutes: 180 + index as i32 * 60,
            tags: Vec::new(),
        },
    )
    .collect()
}

/// 画一张图：尺寸要对得上，不能是一片空白。`height` 为 `None` 时取控件的自然高度。
///
/// Draws one image: the size has to match and it must not be blank. `height`
/// of `None` takes the widget's natural height.
fn shot(widget: &gtk::Widget, name: &str, width: i32, height: Option<i32>) -> gdk::Texture {
    let texture = match height {
        Some(height) => snapshot(widget, width, height),
        None => snapshot_natural(widget, width),
    };
    assert_eq!(texture.width(), width, "{name}: width");
    if let Some(height) = height {
        assert_eq!(texture.height(), height, "{name}: height");
    }
    assert!(!is_blank(&texture), "{name}: the widget drew nothing");
    save_snapshot(&texture, name);
    texture
}

/// 页面刚按 `height` 这么高分配过空间：里面类型为 `type_name` 的内容区应该占了绝大部分
/// 高度。设置页和统计页曾经漏了 `vexpand`，内容区只有标题栏下面的一条。同一类型的控件
/// 可能有好几个（下拉框的弹出层里也各有一个滚动区），看的是最大的那个。
///
/// The page was just allocated `height` pixels high: the content widget of
/// type `type_name` inside has to take nearly all of it. The settings and
/// stats pages once lacked `vexpand`, which left their content a thin strip
/// under the header bar. There can be several widgets of the type (each
/// drop-down's popover has a scrolled window of its own); the largest one
/// is the one looked at.
fn content_takes_the_height(page: &gtk::Widget, type_name: &str, height: i32) {
    let taken = find_all(page, type_name)
        .iter()
        .map(gtk::Widget::height)
        .max()
        .unwrap_or_else(|| panic!("no {type_name} in the page"));
    // 标题栏加上边距最多一百来个像素。
    // The header bar plus margins comes to a little over a hundred pixels.
    assert!(
        taken >= height - 140,
        "{type_name} is only {taken} of {height} pixels high"
    );
}

/// `widget` 的子树里映射着的控件有几个。How many widgets in the subtree of `widget` are mapped.
fn mapped_below(widget: &gtk::Widget) -> usize {
    let mut count = usize::from(widget.is_mapped());
    let mut child = widget.first_child();
    while let Some(current) = child {
        count += mapped_below(&current);
        child = current.next_sibling();
    }
    count
}

/// 等对话框真的打开。libadwaita 的对话框要等帧时钟跳过两拍才打开里面的浮动面板；在那之前
/// 只有对话框自己、它的断点容器和面板三层是映射着的，打开之后面板里的控件才映射。
///
/// Waits for the dialog to really open. A libadwaita dialog opens its
/// floating sheet only after two frame clock ticks; until then just three
/// levels are mapped (the dialog itself, its breakpoint bin and the sheet),
/// and only afterwards do the widgets inside the sheet get mapped.
fn wait_open(dialog: &adw::AlertDialog) {
    let widget = dialog.upcast_ref::<gtk::Widget>();
    pump_until("the dialog opens", Duration::from_secs(10), || {
        mapped_below(widget) > 3
    });
}

/// 取出封面内部实际显示图片的控件。Finds the widget that actually draws the cover image.
fn cover_picture(widget: &gtk::Widget) -> gtk::Picture {
    find(widget, "Kr2Cover")
        .and_then(|cover| find(&cover, "GtkPicture"))
        .and_then(|picture| picture.downcast().ok())
        .expect("the cover picture")
}

/// 按游戏编号检查网格里的封面，等后台加载完成后再测量。
///
/// Checks the grid covers by game id, measuring after background loads finish.
fn assert_grid_cover_heights(page: &gtk::Widget, games: &[Game]) -> i32 {
    let cards: Vec<_> = find_all(page, "Kr2GameCard")
        .into_iter()
        .map(|card| card.downcast::<GameCard>().expect("a game card"))
        .collect();
    assert_eq!(cards.len(), games.len());
    let mut first_width = None;
    for card in cards {
        let game = card.game().expect("the game in the card");
        let picture = cover_picture(card.upcast_ref());
        assert_eq!(picture.height(), 180, "cover height for {}", game.name);
        assert_eq!(picture.content_fit(), gtk::ContentFit::Cover);
        assert_eq!(picture.paintable().is_some(), !game.cover_path.is_empty());
        if game.id == games[0].id {
            first_width = Some(picture.width());
        }
    }
    first_width.expect("the first game's cover width")
}

/// 对话框里的内容控件。The content widget of a dialog.
fn content(dialog: &adw::AlertDialog) -> gtk::Widget {
    dialog
        .extra_child()
        .expect("the content widget of the dialog")
}

/// 给弹着对话框的整个窗口画一张图，和没弹对话框时的 `plain` 比一比：对话框带着一层压暗
/// 的背景盖在窗口上，画面该变了一大半。只看"不是一片空白"不够，窗口本来就画着东西。
///
/// Draws the whole window with a dialog open and compares it with `plain`,
/// the window without one: the dialog lies over the window on a dimming
/// layer, so most of the picture has to change. "Not blank" would not be
/// enough here, as the window has content of its own.
fn dialog_shot(whole: &gtk::Widget, plain: &gdk::Texture, name: &str) {
    let image = shot(whole, name, plain.width(), Some(plain.height()));
    let changed = changed_fraction(plain, &image);
    eprintln!("{name}: {:.0}% of the window changed", changed * 100.0);
    assert!(
        changed > 0.2,
        "{name}: with the dialog open only {:.0}% of the window differs",
        changed * 100.0
    );
}

#[test]
fn pages_and_dialogs_draw_offscreen() {
    let Prepared { scratch, headless } = prepare("snapshots");
    if headless.is_none() {
        assert!(
            std::env::var_os("KR2_REQUIRE_DISPLAY").is_none(),
            "KR2_REQUIRE_DISPLAY is set but there is no headless display (gtk4-broadwayd is needed)"
        );
        eprintln!("skipped: no headless display, and snapshots have to show the window");
        return;
    }
    scratch.open_database();
    // 用横图、长图和无图占位覆盖尺寸回归，其余封面用常规比例。
    // Use a landscape cover, a tall one and a placeholder for the sizing
    // regression; the remaining covers have a conventional aspect ratio.
    let names = [
        "Saya no Uta",
        "[221222][nitroplus]沙耶の唄",
        "Clannad",
        "Steins;Gate",
        "Fate/stay night",
        "Ever17 -the out of infinity-",
        "G-Senjou no Maou",
        "Muv-Luv Alternative",
    ];
    let games: Vec<Game> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let size = match index {
                0 => (320, 120),
                1 => (120, 480),
                2 => return add_game(&scratch, name, None),
                _ => (64, 96),
            };
            let cover = scratch.cover(&format!("cover-{index}"), size, (30 + index * 22) as u8);
            add_game(&scratch, name, Some(&cover))
        })
        .collect();

    run_ui_test("io.github.pigyee.Kirisame.SnapshotTest", move |app| {
        // 显示进程和临时目录都活到测试结束：Broadway 的守护进程归前者管。
        // The display and the scratch directory live until the end of
        // the test; the former owns the Broadway daemon.
        let _headless = headless;
        let window = AppWindow::new(app);
        // 无浏览器时 Broadway 的默认表面较小；保留侧栏和网格所需的空间。
        // Broadway defaults to a smaller surface without a browser; reserve
        // enough room for the sidebar and the grid.
        window.set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1);
        window.set_size_request(WINDOW_SIZE.0, WINDOW_SIZE.1);
        // 真的把窗口显示出来（只在看不见的 Broadway 显示上），控件才会被映射。
        // Really show the window (on the invisible Broadway display
        // only); that is what maps the widgets.
        window.present();
        pump(150);
        let results = search_results();
        // 搜索结果的缩略图"早就下载过"，取的时候直接命中缓存。
        // The thumbnails of the search results were "downloaded long
        // ago"; fetching them comes straight from the cache.
        for (index, entry) in results.iter().enumerate() {
            seed_cover(&window.covers(), &entry.cover_url, (60 + index * 35) as u8);
        }
        let root = window.clone().upcast::<gtk::Widget>();
        let page = |type_name: &str| {
            find(&root, type_name).unwrap_or_else(|| panic!("no {type_name} in the window"))
        };

        // ---- 游戏库页 --------------------------------------------------------
        // Library page.
        window.switch_page("library");
        window.refresh_library();
        let library = page("Kr2LibraryPage");
        let pictures: Vec<_> = find_all(&library, "Kr2GameCard")
            .iter()
            .map(cover_picture)
            .collect();
        pump_until("the grid covers load", Duration::from_secs(10), || {
            pictures.iter().filter(|p| p.paintable().is_some()).count() == games.len() - 1
        });
        wait_for_frame(&root);
        shot(&library, "library", 1200, Some(680));
        content_takes_the_height(&library, "GtkScrolledWindow", 680);
        let wide_cover = assert_grid_cover_heights(&library, &games);
        shot(&library, "library-narrow", 1160, Some(680));
        assert_ne!(assert_grid_cover_heights(&library, &games), wide_cover);

        // ---- 多选模式 --------------------------------------------------------
        // Selection mode.
        window.set_selecting(true);
        let cards: Vec<GameCard> = find_all(&page("Kr2LibraryPage"), "Kr2GameCard")
            .into_iter()
            .filter_map(|card| card.downcast::<GameCard>().ok())
            .collect();
        assert_eq!(cards.len(), games.len());
        for card in cards.iter().take(3) {
            card.set_selected(true);
        }
        assert_eq!(window.selected_game_ids().len(), 3);
        // 勾选框和多选模式的标题栏刚显示出来，等一帧让它们带上样式。
        // The check boxes and the header of selection mode were just
        // shown; one frame lets them pick up their styles.
        wait_for_frame(&root);
        shot(
            &page("Kr2LibraryPage"),
            "library-selecting",
            1200,
            Some(680),
        );
        window.set_selecting(false);

        // ---- 对话框 ----------------------------------------------------------
        // Dialogs. They lie over the window, so from here on the images
        // show the whole window, with the library page behind.
        let whole = window.clone().upcast::<gtk::Widget>();
        // 图标是异步加载的，第一张图里标题栏的按钮还没有图标。先画一张不要的，等图标
        // 回来再画留下的这张。
        // Icons load asynchronously, so in a first image the buttons of
        // the header bar have no icon yet. Draw one to throw away, let
        // the icons come, then draw the one that stays.
        let _ = snapshot(&whole, WINDOW_SIZE.0, WINDOW_SIZE.1);
        pump(300);
        let plain = shot(&whole, "window", WINDOW_SIZE.0, Some(WINDOW_SIZE.1));

        // 添加游戏。Add Game.
        let dialog = window.show_add_game_dialog();
        wait_open(&dialog);
        let add: AddGameDialog = content(&dialog).downcast().expect("the Add Game content");
        add.set_path(Some(&scratch.game_dir("[060224][Key]Clannad")));
        // 选中路径后它自己搜了一次，网络不通；等那次失败的结果回来再换成假的结果。
        // It searched on its own once a path was set and the network is
        // blocked; let that failure land before putting the fake results
        // in its place.
        pump(300);
        add.show_entries(results.clone(), false);
        pump(300);
        dialog_shot(&whole, &plain, "dialog-add-game");
        dialog.close();
        pump(50);

        // 匹配元数据。它打开时自己搜了一次，同样等它失败。
        // Match metadata. It searched on its own when it opened; let that
        // failure land the same way.
        let dialog = window.show_match_dialog(games[1].id);
        wait_open(&dialog);
        let pane: MatchPane = content(&dialog).downcast().expect("the search pane");
        assert!(!pane.query().is_empty());
        pump(300);
        pane.show_entries(results.clone(), false);
        pump(300);
        dialog_shot(&whole, &plain, "dialog-match");
        dialog.close();
        pump(50);

        // 批量导入。三个还没在库里的游戏，加上已经在库里的那些：列表里只能出现新的。
        // Import in bulk. Three games that are not in the library yet,
        // next to the ones that are: only the new ones may be listed.
        let fresh = [
            "Higurashi When They Cry",
            "Umineko no Naku Koro ni",
            "Hanachirasu",
        ];
        for name in fresh {
            scratch.game_dir(name);
        }
        let dialog = window.show_batch_import_dialog();
        wait_open(&dialog);
        let import: BatchImportDialog = content(&dialog).downcast().expect("the import content");
        import.scan(&scratch.dir.join("games"));
        pump_until("the folder scan ends", Duration::from_secs(10), || {
            !import.is_scanning()
        });
        // 上面给"添加游戏"选的路径也还没进游戏库，扫描同样会找到它。
        // The path picked for Add Game above never got into the library
        // either, so the scan finds it too.
        let mut expected: Vec<String> = fresh.iter().map(|name| (*name).to_owned()).collect();
        expected.push("[060224][Key]Clannad".to_owned());
        expected.sort();
        let mut found: Vec<String> = import
            .selected()
            .iter()
            .map(|path| {
                path.file_name()
                    .expect("a game folder has a name")
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        found.sort();
        assert_eq!(
            found, expected,
            "only games missing from the library are listed"
        );
        dialog_shot(&whole, &plain, "dialog-import");
        // 一个都没找到时的样子。What it looks like without a single find.
        std::fs::create_dir_all(scratch.dir.join("empty")).expect("create the empty folder");
        import.scan(&scratch.dir.join("empty"));
        pump_until(
            "the empty folder is scanned",
            Duration::from_secs(10),
            || !import.is_scanning(),
        );
        assert!(import.selected().is_empty());
        dialog_shot(&whole, &plain, "dialog-import-empty");
        dialog.close();
        pump(50);

        // 多选模式下移出游戏库，先问一声。看一眼就取消：它的关闭响应就是"取消"，关掉
        // 对话框等于点了"取消"。
        // Removing from the library in selection mode asks first. Have a
        // look, then cancel: closing is its close response, so closing the
        // dialog is the same as pressing Cancel.
        window.set_selecting(true);
        for card in cards.iter().take(3) {
            card.set_selected(true);
        }
        let chosen: Vec<Game> = games.iter().take(3).cloned().collect();
        let dialog = window
            .batch_operation(chosen, BatchAction::Remove)
            .expect("removing games asks first");
        wait_open(&dialog);
        dialog_shot(&whole, &plain, "dialog-confirm-remove");
        dialog.close();
        pump(50);
        window.set_selecting(false);

        // 启动时发现有游戏的目录不在了。关掉它就是"保留"。
        // Start-up finds games whose folder is gone. Closing it keeps
        // them.
        let dialog = window.show_missing_games_dialog(vec![games[2].clone(), games[5].clone()]);
        wait_open(&dialog);
        dialog_shot(&whole, &plain, "dialog-missing");
        dialog.close();
        pump(50);

        // ---- 统计页、设置页、详情页 ------------------------------------------
        // Stats page, settings page, detail page.
        // 每一页都是刚显示出来的，画之前各等一帧让它们带上样式。
        // Every page was just shown; before each image one frame lets it
        // pick up its styles.
        window.switch_page("stats");
        window.refresh_stats();
        wait_for_frame(&root);
        shot(&page("Kr2StatsPage"), "stats", 760, Some(620));
        content_takes_the_height(&page("Kr2StatsPage"), "GtkScrolledWindow", 620);
        window.switch_page("settings");
        wait_for_frame(&root);
        shot(&page("Kr2SettingsPage"), "settings", 760, Some(620));
        content_takes_the_height(&page("Kr2SettingsPage"), "AdwPreferencesPage", 620);
        window.open_detail(&games[0]);
        let detail = page("Kr2DetailPage");
        let picture = cover_picture(&detail);
        pump_until("the detail cover loads", Duration::from_secs(10), || {
            picture.paintable().is_some()
        });
        wait_for_frame(&root);
        shot(&detail, "detail", 900, Some(640));
        assert_eq!(picture.content_fit(), gtk::ContentFit::Contain);
        assert_eq!((picture.width(), picture.height()), (200, 300));
        let paintable = picture.paintable().expect("the original cover");
        assert_eq!(
            (paintable.intrinsic_width(), paintable.intrinsic_height()),
            (320, 120)
        );
    });
}
