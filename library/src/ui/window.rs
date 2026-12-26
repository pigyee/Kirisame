// SPDX-License-Identifier: AGPL-3.0-only
//! 主窗口，对应 C++ 版的 `AppWindow`（`AppWindow.hpp` / `AppWindow.cpp`）。
//!
//! 窗口的控件在 `ui/window.ui` 里声明：侧栏、三个主页面（游戏库、统计、设置）和一个
//! 导航栈，详情页推到它的根页面之上。这个文件负责四类事情：
//!
//! - 把模板和类型绑定起来，把侧栏的选中项和页面切换连起来；
//! - 持有只此一份的东西：游玩计时器（[`PlaytimeTracker`]）和封面缓存；页面通过
//!   `crate::ui::common::ancestor_window` 找到窗口来用它们；
//! - 把页面发出的请求做成动作：启动游戏、同步存档、打开或移除游戏、批量刷新元数据；
//!   这些动作产生的提示条也从这里发出，整个窗口共用一个 toast 浮层；
//! - 在合适的时机让页面刷新：游戏启动或退出、同步完成、切换页面时。
//!
//! 游戏进程退出时计时器回调 [`AppWindow::game_exited`]；每 10 秒一次的心跳
//! （`AppWindow::heartbeat`）把运行中游戏的时长写进数据库，并让显示中的详情页更新
//! 累计时长。启动时还会检查有没有游戏的路径已经不在了
//! （[`AppWindow::check_missing_games`]），有的话弹一个模态对话框问用户是否保留。
//!
//! 后台任务（同步、刷新元数据、检查路径）完成后的回调要跨线程，不能直接捕获窗口；
//! 它们带着窗口的 [`glib::SendWeakRef`]，回到界面线程后再升级。
//!
//! The main window, the counterpart of `AppWindow` (`AppWindow.hpp` /
//! `AppWindow.cpp`) in the C++ version.
//!
//! The widgets are declared in `ui/window.ui`: the sidebar, the three main
//! pages (library, stats, settings) and a navigation stack that detail pages
//! are pushed onto. This file does four things:
//!
//! - bind the template to the type and connect the sidebar selection to the
//!   page switch;
//! - own what exists only once: the playtime tracker ([`PlaytimeTracker`])
//!   and the cover cache; pages reach them through the window found with
//!   `crate::ui::common::ancestor_window`;
//! - turn the requests of the pages into actions: launching a game, syncing
//!   saves, opening or removing a game, refreshing all metadata; the toasts
//!   of these actions are shown from here too, the whole window sharing one
//!   toast overlay;
//! - have the pages refresh at the right moments: a game started or exited,
//!   a sync finished, the page switched.
//!
//! When a game process exits the tracker calls [`AppWindow::game_exited`]; a
//! heartbeat every 10 seconds (`AppWindow::heartbeat`) writes the length
//! of running games to the database and updates the total on a detail page
//! that is being shown. At start-up the window also checks whether the path
//! of any game is gone ([`AppWindow::check_missing_games`]) and, if so, asks
//! in one modal dialog whether to keep them.
//!
//! Callbacks of background tasks (sync, metadata refresh, path check) cross
//! threads and must not capture the window directly; they carry a
//! [`glib::SendWeakRef`] of it and upgrade it back on the UI thread.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use gtk::glib;

use crate::cover::CoverCache;
use crate::i18n::{tr, trf};
use crate::launcher;
use crate::meta::{self, MetaEntry, Searcher, Source};
use crate::model::{Game, GameStatus, SortKey};
use crate::playtime::{LaunchDefaults, LaunchError, PlaytimeTracker};
use crate::scanner;
use crate::settings::{self, keys};
use crate::sync::{self, Direction, SyncService};
use crate::ui::add_game_dialog::AddGameDialog;
use crate::ui::batch_import_dialog::BatchImportDialog;
use crate::ui::common::{CANCEL, confirm, missing_games, missing_games_body, send_weak};
use crate::ui::detail_page::DetailPage;
use crate::ui::library_page::LibraryPage;
use crate::ui::match_pane::MatchPane;
use crate::ui::settings_page::SettingsPage;
use crate::ui::stats_page::StatsPage;

/// 心跳间隔（秒）：每隔这么久把运行中游戏的时长写进数据库。
/// Heartbeat interval in seconds: how often the length of running games is
/// written to the database.
const HEARTBEAT_SECONDS: u32 = 10;

/// 窄到这个点（sp）就算窄窗口：详情页的封面栏和信息栏改成上下排列。
/// From this width (in sp) down the window counts as narrow: on a detail
/// page the cover column and the info column stack.
const NARROW_WIDTH: f64 = 600.0;

/// 详情页在导航栈里的标记；一个游戏只叠一层。
/// Tag of a detail page in the navigation stack; one layer per game.
fn detail_tag(game_id: i64) -> String {
    format!("game-{game_id}")
}

/// 启动游戏失败时给用户看的提示。
///
/// The message shown to the user when a game could not be started.
fn launch_error_message(error: &LaunchError) -> String {
    match error {
        LaunchError::AlreadyRunning => tr("game_running"),
        LaunchError::PlayerNotFound { ons } => tr(if *ons {
            "ons_missing"
        } else {
            "player_missing"
        }),
        // GLib 的报错可能带换行，提示条只有一行。
        // GLib's message may contain line breaks; a toast has one line.
        LaunchError::SpawnFailed(message) => trf("launch_failed", &[&message.replace('\n', " ")]),
    }
}

/// 把一条元数据写回一个游戏记录（见 [`MetaEntry::apply_to`]），返回是否写成了。
///
/// 只在借到数据库的一小会儿里做。封面换了地址时清掉记着的文件路径（缓存的文件是按
/// 地址命名的，旧文件对不上新地址），界面显示到这个游戏时会按新地址重新下载；按
/// "隐藏敏感封面"的设置不该显示的封面，地址和路径一起清掉。
///
/// Writes one metadata entry into a game record (see [`MetaEntry::apply_to`])
/// and tells whether it went through.
///
/// Only the short moment of borrowing the database is used. When the cover
/// URL changed, the recorded file path is cleared (cached files are named
/// after the URL, so the old file does not match) and the UI downloads it
/// again from the new address when the game is shown; a cover that must not
/// be shown by the "hide sensitive covers" setting loses its URL and path.
fn apply_metadata(game_id: i64, entry: &MetaEntry, hide_nsfw: bool) -> bool {
    crate::db::with_shared(|db| {
        let Ok(Some(mut game)) = db.game_by_id(game_id) else {
            return false;
        };
        let cover_changed = game.cover_url != entry.cover_url;
        entry.apply_to(&mut game);
        if !entry.cover_allowed(hide_nsfw) {
            game.cover_url.clear();
            game.cover_path.clear();
        } else if cover_changed {
            game.cover_path.clear();
        }
        db.update_game(&game).is_ok()
    })
    .unwrap_or(false)
}

/// 对多选模式下勾中的一批游戏要做的事。
///
/// What to do with the batch of games checked in selection mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchAction {
    /// 上传或下载存档。Upload or download saves.
    Sync(Direction),
    /// 删掉云端的存档。Delete the saves on the cloud.
    DeleteRemote,
    /// 删掉本机的存档。Delete the saves on this computer.
    DeleteLocal,
    /// 移出游戏库。Remove from the library.
    Remove,
}

impl BatchAction {
    /// 做了就收不回来的操作。多选时正在运行的游戏不参与这些操作。
    ///
    /// The operations that cannot be taken back. Running games take no part
    /// in them during a batch.
    fn is_destructive(&self) -> bool {
        !matches!(self, Self::Sync(_))
    }
}

/// 添加一个游戏可能的失败。Why adding a game can fail.
enum AddError {
    /// 这个路径已经在游戏库里。The path is already in the library.
    AlreadyThere,
    /// 写数据库没成，带着原因。Writing the database failed, with the reason.
    Failed(String),
}

/// 拿游戏的名字当搜索词：VNDB 认库里现在的名称（多半是它的标题），TouchGal 认原来的
/// 目录名；哪一个是空的就用另一个。
///
/// The game's name as a search term: VNDB knows the name the library has
/// now (mostly its own title), TouchGal the original folder name; when one
/// is empty the other is used.
fn search_term(game: &Game, by_name: bool) -> String {
    if by_name || game.original_name.is_empty() {
        game.name.clone()
    } else {
        game.original_name.clone()
    }
}

/// 现在的时刻，离 1970-01-01 的秒数；取不到时为 0。
///
/// Now, in seconds since 1970-01-01; 0 when it cannot be read.
fn unix_now() -> i64 {
    glib::DateTime::now_local()
        .map(|now| now.to_unix())
        .unwrap_or(0)
}

mod imp {
    use adw::subclass::prelude::*;
    use gtk::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild, glib};

    use super::*;
    use crate::i18n::tr;

    /// 主窗口的实例数据。带 `#[template_child]` 的字段与 `ui/window.ui` 里同名的 `id`
    /// 一一对应，少一个字段不会报错，多一个或写错名字会在创建窗口时 panic。
    ///
    /// Instance data of the main window. Each `#[template_child]` field matches
    /// the `id` of the same name in `ui/window.ui`; an id without a field is
    /// fine, a field without an id (or with a misspelled one) panics when the
    /// window is created.
    #[derive(CompositeTemplate)]
    #[template(file = "../../ui/window.ui")]
    pub struct AppWindow {
        /// 全窗口共用的提示条浮层。Toast overlay shared by the whole window.
        #[template_child]
        pub toasts: TemplateChild<adw::ToastOverlay>,
        /// 导航栈，详情页推到它的根页面之上。Navigation stack; detail pages are
        /// pushed above its root page.
        #[template_child]
        pub nav: TemplateChild<adw::NavigationView>,
        /// 三个主页面的页面栈。Stack holding the three main pages.
        #[template_child]
        pub pages: TemplateChild<gtk::Stack>,
        /// 侧栏的导航列表。Navigation list in the sidebar.
        #[template_child]
        pub nav_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub nav_library_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub nav_stats_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub nav_settings_label: TemplateChild<gtk::Label>,
        /// 三个主页面，按侧栏的三项排列。
        /// The three main pages, in the order of the sidebar entries.
        #[template_child]
        pub library_page: TemplateChild<LibraryPage>,
        #[template_child]
        pub stats_page: TemplateChild<StatsPage>,
        #[template_child]
        pub settings_page: TemplateChild<SettingsPage>,
        /// 运行中的游戏和游玩时长的记录器。构造时先放一个什么都不做的，
        /// `constructed()` 里换成会在游戏退出时回调本窗口的那个。
        ///
        /// Tracker of the running games and their playtime. It starts out as
        /// one that does nothing; `constructed()` swaps in the one that
        /// calls back into this window when a game exits.
        pub tracker: RefCell<PlaytimeTracker>,
        /// 封面缓存。The cover cache.
        pub covers: CoverCache,
        /// 有一次元数据刷新正在后台跑。
        /// A metadata refresh is running in the background.
        pub refreshing: Cell<bool>,
        /// "窄窗口"断点，挂在窗口上；每个详情页创建后往里登记自己的两个属性。
        /// The "narrow window" breakpoint, attached to the window; every
        /// detail page registers its two properties with it when created.
        pub narrow: RefCell<Option<adw::Breakpoint>>,
    }

    impl Default for AppWindow {
        fn default() -> Self {
            Self {
                toasts: Default::default(),
                nav: Default::default(),
                pages: Default::default(),
                nav_list: Default::default(),
                title_label: Default::default(),
                nav_library_label: Default::default(),
                nav_stats_label: Default::default(),
                nav_settings_label: Default::default(),
                library_page: Default::default(),
                stats_page: Default::default(),
                settings_page: Default::default(),
                tracker: RefCell::new(PlaytimeTracker::new(|_| {})),
                covers: CoverCache::default(),
                refreshing: Cell::new(false),
                narrow: RefCell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AppWindow {
        // 必须与 ui/window.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/window.ui.
        const NAME: &'static str = "Kr2AppWindow";
        type Type = super::AppWindow;
        type ParentType = adw::ApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
            // 模板里直接写了这三个自定义控件，先让它们的类型登记好（各自的
            // class_init 会绑定它们自己的模板），再来绑定窗口的模板。
            //
            // The template names these three custom widgets; register their
            // types first (their class_init binds their own templates) before
            // the window's template is bound.
            LibraryPage::static_type();
            StatsPage::static_type();
            SettingsPage::static_type();
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for AppWindow {
        fn constructed(&self) {
            // 先让父类完成构造，模板里的子控件之后才可用。
            // Let the parent finish constructing first; the template children
            // only exist afterwards.
            self.parent_constructed();
            let obj = self.obj();

            // 需要翻译的文字都在这里设置，模板文件本身不含译文。
            // Every translated string is set here; the template holds none.
            obj.set_title(Some(&tr("app_title")));
            self.title_label.set_label(&tr("app_title"));
            self.nav_library_label.set_label(&tr("nav_library"));
            self.nav_stats_label.set_label(&tr("nav_stats"));
            self.nav_settings_label.set_label(&tr("nav_settings"));

            // 计时器：游戏进程退出时回到这里收尾（弱引用，不会形成循环）。
            // Tracker: a game process exiting comes back here (weakly, so no
            // reference cycle).
            *self.tracker.borrow_mut() = PlaytimeTracker::new(glib::clone!(
                #[weak]
                obj,
                move |game_id| obj.game_exited(game_id)
            ));

            // 侧栏选中哪一项，页面栈就显示对应的那一页（行上的 name 属性就是页面名）。
            // Selecting a sidebar entry shows the matching stack page (the
            // row's name property is the page name).
            self.nav_list.connect_row_selected(glib::clone!(
                #[weak]
                obj,
                move |_list, row| {
                    if let Some(row) = row {
                        obj.switch_page(&row.widget_name());
                    }
                }
            ));
            // 初始选中第一项（游戏库）。
            // The first entry (Library) is selected initially.
            if let Some(first) = self.nav_list.row_at_index(0) {
                self.nav_list.select_row(Some(&first));
            }
            obj.refresh_library();

            // 窄窗口断点。导航页自己不支持断点，所以挂在窗口上，详情页创建时再来登记
            // （见 AppWindow::open_detail）。
            // The narrow-window breakpoint. Navigation pages do not support
            // breakpoints of their own, so it hangs off the window and detail
            // pages register with it when created (see AppWindow::open_detail).
            let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                NARROW_WIDTH,
                adw::LengthUnit::Sp,
            ));
            obj.add_breakpoint(narrow.clone());
            *self.narrow.borrow_mut() = Some(narrow);

            // 心跳：把运行中游戏的时长写进数据库，顺便让显示中的详情页更新数字。
            // Heartbeat: writes the length of running games to the database
            // and has a detail page being shown update its figures.
            glib::timeout_add_seconds_local(
                HEARTBEAT_SECONDS,
                glib::clone!(
                    #[weak]
                    obj,
                    // 窗口没了就不再跳。
                    // Stop beating once the window is gone.
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        obj.heartbeat();
                        glib::ControlFlow::Continue
                    }
                ),
            );

            // 关窗口时把计时器收尾，然后照常关闭。
            // Wrap the tracker up when the window closes, then close as usual.
            obj.connect_close_request(glib::clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_| {
                    obj.imp().tracker.borrow_mut().shutdown();
                    glib::Propagation::Proceed
                }
            ));
        }
    }

    impl WidgetImpl for AppWindow {}
    impl WindowImpl for AppWindow {}
    impl ApplicationWindowImpl for AppWindow {}
    impl AdwApplicationWindowImpl for AppWindow {}
}

use adw::prelude::*;
use glib::subclass::types::ObjectSubclassIsExt;

glib::wrapper! {
    /// Kirisame 游戏库的主窗口。The main window of the Kirisame library.
    pub struct AppWindow(ObjectSubclass<imp::AppWindow>)
        @extends adw::ApplicationWindow, gtk::ApplicationWindow, gtk::Window, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable,
        gtk::Native, gtk::ConstraintTarget, gtk::Root, gtk::ShortcutManager;
}

impl AppWindow {
    /// 创建并关联到 `app` 的主窗口。Creates the main window for `app`.
    pub fn new(app: &adw::Application) -> Self {
        glib::Object::builder().property("application", app).build()
    }

    /// 显示名称为 `name` 的主页面（`"library"`、`"stats"` 或 `"settings"`），并把侧栏切到
    /// 对应的那一项。
    ///
    /// 统计页和设置页的数据在显示的时候才读；游戏库页平时就保持着最新。
    ///
    /// Shows the main page called `name` (`"library"`, `"stats"` or
    /// `"settings"`) and selects the matching entry of the sidebar.
    ///
    /// The stats and settings pages read their data when they are shown; the
    /// library page is kept up to date all along.
    pub fn switch_page(&self, name: &str) {
        let imp = self.imp();
        let page = match name {
            "library" => imp.library_page.upcast_ref::<gtk::Widget>(),
            "stats" => {
                imp.stats_page.refresh();
                imp.stats_page.upcast_ref::<gtk::Widget>()
            }
            "settings" => {
                imp.settings_page.load();
                imp.settings_page.upcast_ref::<gtk::Widget>()
            }
            _ => return,
        };
        imp.pages.set_visible_child(page);
        // 侧栏跟着选到对应的那一项。从侧栏点进来时它本来就选着，这里什么都不变；从代码直接
        // 切页面时把两边对齐：侧栏重新拿到焦点时会再报一次它选中的那一行，两边不一致的话
        // 页面会被它换回去。
        //
        // The sidebar entry is selected as well. When the switch came from a
        // click there it is selected already and nothing changes; when code
        // switches pages directly this keeps the two in step: once the
        // sidebar takes the focus again it reports its selected row once
        // more, and out of step the page would be switched back.
        for index in 0.. {
            match imp.nav_list.row_at_index(index) {
                Some(row) if row.widget_name().as_str() == name => {
                    imp.nav_list.select_row(Some(&row));
                    break;
                }
                Some(_) => {}
                None => break,
            }
        }
    }

    /// 在底部弹出一条 3 秒后消失的提示。
    /// Shows a toast at the bottom that disappears after 3 seconds.
    pub fn toast(&self, message: &str) {
        let toast = adw::Toast::new(message);
        toast.set_timeout(3);
        self.imp().toasts.add_toast(toast);
    }

    /// 弹出一条带"查看日志"按钮的提示（6 秒），按钮打开存档同步日志。
    ///
    /// 按钮触发的动作 `app.open-sync-log` 在 `app.rs` 里注册，所以这个窗口必须
    /// 属于注册了该动作的 AdwApplication。
    ///
    /// Shows a toast (6 seconds) with a "view log" button that opens the save
    /// sync log.
    ///
    /// The button activates the action `app.open-sync-log`, registered in
    /// `app.rs`; the window must therefore belong to the AdwApplication that
    /// registered it.
    pub fn toast_log(&self, message: &str) {
        let toast = adw::Toast::new(message);
        toast.set_timeout(6);
        toast.set_button_label(Some(&tr("open_log")));
        toast.set_action_name(Some("app.open-sync-log"));
        self.imp().toasts.add_toast(toast);
    }

    /// 窗口用的封面缓存（克隆出来的实例共用同一个目录和"正在下载"表）。
    ///
    /// The cover cache the window uses (clones share the directory and the
    /// map of downloads in flight).
    pub fn covers(&self) -> CoverCache {
        self.imp().covers.clone()
    }

    // ------------------------------------------------------------ games

    /// 启动 `game` 并开始计时。失败时用提示条说明原因；成败都会刷新游戏库（成功后
    /// 卡片上多一个"运行中"的圆点）。
    ///
    /// Starts `game` and begins timing. A failure is explained in a toast;
    /// the library is refreshed either way (on success the card gets its
    /// "running" dot).
    pub fn launch_game(&self, game: &Game) {
        let defaults = self.launch_defaults();
        let result = self.imp().tracker.borrow_mut().launch(game, &defaults);
        if let Err(error) = &result {
            self.toast(&launch_error_message(error));
        }
        self.refresh_library();
    }

    /// 游戏进程退出了（由计时器在界面线程上调用）：收尾这一局、刷新各页。
    ///
    /// The game process exited (called by the tracker on the UI thread):
    /// wraps the run up and refreshes the pages.
    pub fn game_exited(&self, game_id: i64) {
        if self.imp().tracker.borrow_mut().finish(game_id).is_some() {
            self.refresh_library();
            self.refresh_stats();
            if let Some(page) = self.visible_detail() {
                page.refresh_if_showing(game_id);
            }
        }
    }

    /// 游戏是否正在运行。Whether the game is running.
    pub fn is_running(&self, game_id: i64) -> bool {
        self.imp().tracker.borrow().is_running(game_id)
    }

    /// 运行中的游戏的编号。Ids of the running games.
    pub fn running_ids(&self) -> Vec<i64> {
        self.imp().tracker.borrow().running_ids()
    }

    /// 游戏这一局已经玩了多久（秒）；没在运行时为 0。
    ///
    /// Seconds played in the current run; 0 when not running.
    pub fn current_seconds(&self, game_id: i64) -> i64 {
        self.imp().tracker.borrow().current_seconds(game_id)
    }

    /// 按"设置"里的值算出启动游戏要用的默认值：默认窗口尺寸，以及"退出后自动上传"
    /// （要设置里打开，并且填了 WebDAV 服务器地址）。
    ///
    /// Works out the launch defaults from the settings: the default window
    /// size, and "upload after exit" (on in the settings, and a WebDAV
    /// server address filled in).
    fn launch_defaults(&self) -> LaunchDefaults {
        let Some(db) = crate::db::lock_shared() else {
            let (width, height) = settings::DEFAULT_WINDOW_SIZE;
            return LaunchDefaults {
                width,
                height,
                auto_upload: false,
            };
        };
        let (width, height) = settings::default_window_size(&db);
        let auto_upload = settings::get_bool(&db, keys::AUTO_UPLOAD_ON_EXIT, true)
            && !settings::get(&db, keys::WEBDAV_URL, "").trim().is_empty();
        LaunchDefaults {
            width,
            height,
            auto_upload,
        }
    }

    /// 打开 `game` 的详情页。这个游戏的详情页已经在导航栈里时直接回到它。
    ///
    /// Opens the detail page of `game`. When the page of this game is already
    /// on the navigation stack, it is returned to instead.
    pub fn open_detail(&self, game: &Game) {
        let imp = self.imp();
        let tag = detail_tag(game.id);
        if let Some(page) = imp.nav.find_page(&tag) {
            if let Ok(page) = page.downcast::<DetailPage>() {
                page.reload();
                imp.nav.pop_to_page(&page);
            }
            return;
        }
        let page = DetailPage::new();
        page.set_tag(Some(&tag));
        page.set_game(game);
        // 窗口变窄时这一页要改的两个属性登记到窗口的断点上。
        // The two properties this page changes on narrow windows are
        // registered with the window's breakpoint.
        if let Some(narrow) = imp.narrow.borrow().clone() {
            page.attach_narrow_breakpoint(&narrow);
        }
        imp.nav.push(&page);
    }

    /// 把游戏移出游戏库（连同它的游玩记录和同步状态；不碰磁盘上的文件），开着它的
    /// 详情页的话先收起，然后刷新各页。
    ///
    /// Removes a game from the library together with its sessions and sync
    /// state (files on disk are not touched), closes its detail page if it is
    /// open, then refreshes the pages.
    pub fn remove_game(&self, game_id: i64) {
        let removed = crate::db::with_shared(|db| db.remove_game(game_id).is_ok()).unwrap_or(false);
        if !removed {
            return;
        }
        if self
            .visible_detail()
            .is_some_and(|page| page.game_id() == game_id)
        {
            self.imp().nav.pop();
        }
        self.refresh_library();
        self.refresh_stats();
    }

    // ------------------------------------------------------------ saves

    /// 在后台同步 `game` 的存档，结果用提示条报告；失败的原因在同步日志里，提示条上
    /// 的按钮可以打开它。
    ///
    /// Syncs the saves of `game` in the background and reports the result in a
    /// toast; the reason of a failure is in the sync log, which the button on
    /// the toast opens.
    pub fn sync_saves(&self, game: &Game, direction: Direction) {
        self.toast(&tr("sync_running"));
        let game_id = game.id;
        let window = send_weak(self);
        sync::sync_async(game.clone(), direction, move |outcome| {
            let Some(window) = window.upgrade() else {
                return;
            };
            if !outcome.ok {
                // 完整的经过在日志里，提示条上只放第一条说明。
                // The whole story is in the log; the toast only carries the
                // first message.
                let first = outcome
                    .log
                    .messages
                    .first()
                    .cloned()
                    .unwrap_or_else(|| trf("sync_failed", &[&"?"]));
                window.toast_log(&first);
            } else if outcome.transferred == 0 {
                window.toast(&tr("sync_none"));
            } else {
                window.toast(&trf(
                    if direction == Direction::Upload {
                        "sync_uploaded"
                    } else {
                        "sync_downloaded"
                    },
                    &[&outcome.transferred],
                ));
            }
            window.refresh_library();
            window.refresh_stats();
            if let Some(page) = window.visible_detail() {
                page.refresh_if_showing(game_id);
            }
        });
    }

    /// 在后台测试 WebDAV 连接，结果用提示条报告。
    ///
    /// Tests the WebDAV connection in the background and reports in a toast.
    pub fn test_webdav(&self) {
        let client = crate::db::with_shared(SyncService::dav_from_settings).flatten();
        let Some(client) = client else {
            self.toast(&tr("webdav_not_configured"));
            return;
        };
        self.toast(&tr("sync_running"));
        let window = send_weak(self);
        crate::http::run_async(
            move || client.test_connection().map(|_| ()),
            move |result| {
                let Some(window) = window.upgrade() else {
                    return;
                };
                match result {
                    Ok(()) => window.toast(&tr("webdav_ok")),
                    Err(err) => window.toast(&trf("sync_failed", &[&err])),
                }
            },
        );
    }

    // --------------------------------------------------------- metadata

    /// 按设置里当前的元数据来源，重新取每一个游戏的元数据（名称、评分、标签、封面）。
    /// 在后台一个接一个地做，每更新一个游戏库就刷新一次，全部做完弹一条提示。
    ///
    /// Re-fetches the metadata (name, rating, tags, cover) of every game from
    /// the metadata source currently set. It runs in the background one game
    /// after another; the library refreshes as each one is updated, and a
    /// toast marks the end.
    pub fn refresh_all_metadata(&self) {
        if !self.begin_metadata_refresh() {
            return;
        }
        let Some((source, hide_nsfw, games)) = crate::db::with_shared(|db| {
            (
                meta::current(db),
                settings::get_bool(db, keys::VNDB_NSFW_HIDE, false),
                db.list_games("", None, SortKey::Added).unwrap_or_default(),
            )
        }) else {
            self.imp().refreshing.set(false);
            return;
        };
        // 客户端在借数据库的时候建好（token、标题语言都在里面），之后联网时不再
        // 占着数据库。
        //
        // The clients are built while the database is borrowed (token and
        // title language are in there); the database is not held during the
        // network calls.
        let vndb = crate::db::with_shared(crate::vndb::VndbClient::from_settings);
        let touchgal = crate::touchgal::TouchGalClient::new();
        // TouchGal 认中文的目录名，VNDB 认库里现在的名称（多半是它的标题）。
        // TouchGal knows Chinese folder names; VNDB knows the name the
        // library has now (mostly its own title).
        let search_by_name = source == Source::Vndb;

        let window = send_weak(self);
        let done_window = window.clone();
        crate::http::run_async(
            move || {
                let mut updated = 0;
                for game in games {
                    let query = if search_by_name || game.original_name.is_empty() {
                        game.name.clone()
                    } else {
                        game.original_name.clone()
                    };
                    let found = if search_by_name {
                        vndb.as_ref().map_or_else(
                            || Err(String::from("VNDB client is unavailable")),
                            |client| client.search(&query, 1),
                        )
                    } else {
                        touchgal.search(&query, 1)
                    };
                    let Some(mut entries) = found.ok() else {
                        continue;
                    };
                    if entries
                        .pop()
                        .is_some_and(|entry| apply_metadata(game.id, &entry, hide_nsfw))
                    {
                        updated += 1;
                        // 每更新一个就让网格跟上；这一步要回到界面线程。
                        // The grid follows each update; this step has to
                        // happen on the UI thread.
                        let window = window.clone();
                        crate::http::on_main(move || {
                            if let Some(window) = window.upgrade() {
                                window.refresh_library();
                            }
                        });
                    }
                }
                updated
            },
            move |_updated| {
                let Some(window) = done_window.upgrade() else {
                    return;
                };
                window.end_metadata_refresh("meta_refresh_done");
            },
        );
    }

    /// 换了标题语言之后，按 VNDB 编号重新取每个已匹配游戏的 VNDB 数据。
    ///
    /// After the title language changed, re-fetches the VNDB data of every
    /// matched game by its VNDB id.
    pub fn refresh_vndb_entries(&self) {
        if !self.begin_metadata_refresh() {
            return;
        }
        let Some((hide_nsfw, entries)) = crate::db::with_shared(|db| {
            (
                settings::get_bool(db, keys::VNDB_NSFW_HIDE, false),
                db.list_games("", None, SortKey::Added)
                    .unwrap_or_default()
                    .into_iter()
                    // TouchGal 的编号以 "tg:" 开头，VNDB 里没有对应的条目。
                    // TouchGal ids start with "tg:" and have no VNDB entry.
                    .filter(|game| game.vndb_id.starts_with('v') && game.vndb_id != "v")
                    .map(|game| (game.id, game.vndb_id))
                    .collect::<Vec<_>>(),
            )
        }) else {
            self.imp().refreshing.set(false);
            return;
        };
        let client = crate::db::with_shared(crate::vndb::VndbClient::from_settings);
        let window = send_weak(self);
        let done_window = window.clone();
        crate::http::run_async(
            move || {
                let Some(client) = client else {
                    return;
                };
                for (game_id, vndb_id) in entries {
                    let Some(entry) = client.by_id(&vndb_id).ok().flatten() else {
                        continue;
                    };
                    if apply_metadata(game_id, &entry, hide_nsfw) {
                        let window = window.clone();
                        crate::http::on_main(move || {
                            if let Some(window) = window.upgrade() {
                                window.refresh_library();
                            }
                        });
                    }
                }
            },
            move |()| {
                let Some(window) = done_window.upgrade() else {
                    return;
                };
                window.end_metadata_refresh("vndb_refresh_done");
            },
        );
    }

    /// 开始一次后台的元数据刷新；已经有一个在跑时不开始第二个，返回 `false`。
    ///
    /// Begins a background metadata refresh; does not start a second one
    /// while another runs and returns `false` then.
    fn begin_metadata_refresh(&self) -> bool {
        if self.imp().refreshing.replace(true) {
            return false;
        }
        self.toast(&tr("searching"));
        true
    }

    /// 一次元数据刷新结束：解除"正在刷新"的标记，刷新页面并提示。
    ///
    /// Ends a metadata refresh: clears the "refreshing" flag, refreshes the
    /// pages and tells the user.
    fn end_metadata_refresh(&self, done_key: &str) {
        self.imp().refreshing.set(false);
        self.refresh_library();
        self.refresh_stats();
        self.toast(&tr(done_key));
    }

    // ----------------------------------------------------------- adding

    /// 打开"添加游戏"的对话框，返回弹出的那个对话框。
    ///
    /// 对话框里的内容是 [`AddGameDialog`]：选一个游戏目录或 XP3 文件，按它的名字搜索
    /// 元数据。在结果里选定一条，就带着这条元数据添加；按"暂不匹配，直接添加"则只按
    /// 路径猜出的标题添加。已经在库里的路径不重复添加，只提示。
    ///
    /// Opens the Add Game dialog and returns the dialog it showed.
    ///
    /// The content is an [`AddGameDialog`]: pick a game folder or an XP3 file
    /// and search metadata by its name. Picking one of the results adds the
    /// game with that entry; Add without matching adds it with only the title
    /// guessed from the path. A path that is already in the library is not
    /// added a second time, only reported.
    pub fn show_add_game_dialog(&self) -> adw::AlertDialog {
        /// "暂不匹配，直接添加"的响应名。Response name of Add without matching.
        const SKIP: &str = "skip";

        let content = AddGameDialog::new();
        let dialog = adw::AlertDialog::builder()
            .heading(tr("add_game_title"))
            .extra_child(&content)
            .build();
        dialog.add_response(CANCEL, &tr("cancel"));
        dialog.add_response(SKIP, &tr("add_skip"));
        dialog.set_default_response(Some(CANCEL));
        dialog.set_close_response(CANCEL);
        dialog.set_response_appearance(SKIP, adw::ResponseAppearance::Suggested);
        // 还没选中路径时"直接添加"点不动。
        // Add without matching cannot be pressed before a path is chosen.
        dialog.set_response_enabled(SKIP, false);
        content.connect_picked(glib::clone!(
            #[weak]
            dialog,
            move |path| dialog.set_response_enabled(SKIP, path.is_some())
        ));

        // 在结果里选定一条：带着它添加，然后关对话框。关闭算作"取消"响应，所以下面
        // 等响应的那段不会再添加一次。
        //
        // Picking one of the results adds the game with it and closes the
        // dialog. Closing counts as the "cancel" response, so the part below
        // that waits for the response does not add again.
        let weak_content = content.downgrade();
        let picked_window = self.clone();
        let picked_dialog = dialog.clone();
        content.connect_selected(glib::clone!(
            #[weak]
            picked_window,
            #[weak]
            picked_dialog,
            move |entry| {
                if let Some(content) = weak_content.upgrade()
                    && let Some(path) = content.path()
                {
                    picked_window.add_game(&path, Some(&entry));
                    picked_dialog.close();
                }
            }
        ));

        let window = self.clone();
        let shown = dialog.clone();
        glib::spawn_future_local(async move {
            if shown.choose_future(Some(&window)).await == SKIP
                && let Some(path) = content.path()
            {
                window.add_game(&path, None);
            }
        });
        dialog
    }

    /// 把 `path`（游戏目录或 XP3 文件）加进游戏库：引擎按目录里的文件判断，窗口尺寸
    /// 取设置里的默认值；`entry` 是选定的元数据，没有就只有从路径猜出的标题。成功后
    /// 刷新游戏库并提示。
    ///
    /// Adds `path` (a game folder or an XP3 file) to the library: the engine
    /// is told from the files in the folder, the window size comes from the
    /// defaults in the settings, and `entry` is the picked metadata, without
    /// which only the title guessed from the path is set. The library is
    /// refreshed and a toast follows on success.
    pub(crate) fn add_game(&self, path: &Path, entry: Option<&MetaEntry>) -> Option<i64> {
        match self.insert_game(path, entry) {
            Ok(id) => {
                self.refresh_library();
                self.toast(&tr("add_done"));
                Some(id)
            }
            Err(AddError::AlreadyThere) => {
                self.toast(&tr("add_exists"));
                None
            }
            Err(AddError::Failed(reason)) => {
                self.toast(&trf("add_failed", &[&reason]));
                None
            }
        }
    }

    /// 只写数据库，不刷新界面也不提示；批量导入用。返回新游戏的编号。
    ///
    /// Only writes the database, without refreshing or toasting; that is for
    /// importing in bulk. Returns the id of the new game.
    fn insert_game(&self, path: &Path, entry: Option<&MetaEntry>) -> Result<i64, AddError> {
        let path_text = path.to_string_lossy().into_owned();
        // 看目录里的文件判断引擎，可能要等磁盘，所以放在拿数据库之前。
        //
        // Telling the engine from the folder's files may wait on the disk, so
        // it happens before the database is taken.
        let engine = launcher::detect_engine(&path_text);
        let title = scanner::title_from_path(&path_text);
        let Some(db) = crate::db::lock_shared() else {
            return Err(AddError::Failed("the database is not available".to_owned()));
        };
        if db.game_by_path(&path_text).ok().flatten().is_some() {
            return Err(AddError::AlreadyThere);
        }
        let (win_w, win_h) = settings::default_window_size(&db);
        let fullscreen = i32::from(settings::get_bool(&db, keys::DEFAULT_FULLSCREEN, false));
        // 按设置不该显示的封面，地址一起不留。
        //
        // A cover that must not be shown by the settings loses its URL too.
        let hide_nsfw = settings::get_bool(&db, keys::VNDB_NSFW_HIDE, false);
        let mut game = Game {
            path: path_text,
            name: title.clone(),
            original_name: title,
            engine: engine.as_i32(),
            added_at: unix_now(),
            status: GameStatus::NotStarted.as_i32(),
            win_w,
            win_h,
            fullscreen,
            ..Default::default()
        };
        if let Some(entry) = entry {
            entry.apply_to(&mut game);
            if !entry.cover_allowed(hide_nsfw) {
                game.cover_url.clear();
            }
        }
        db.add_game(&game)
            .map_err(|error| AddError::Failed(error.to_string()))
    }

    /// 打开"批量导入"的对话框，返回弹出的那个对话框：选一个目录，列出里面找到的、还
    /// 不在库里的游戏，勾选后导入。导入完在后台给每个新游戏找一条元数据。
    ///
    /// Opens the Import in Bulk dialog and returns the dialog it showed: pick
    /// a folder, see the games found in it that are not in the library yet,
    /// check some and import them. Afterwards one metadata entry is looked up
    /// for every new game in the background.
    pub fn show_batch_import_dialog(&self) -> adw::AlertDialog {
        /// "导入所选"的响应名。Response name of Import selected.
        const IMPORT: &str = "import";

        let content = BatchImportDialog::new();
        let dialog = adw::AlertDialog::builder()
            .heading(tr("batch_import"))
            .extra_child(&content)
            .build();
        dialog.add_response(CANCEL, &tr("cancel"));
        dialog.add_response(IMPORT, &tr("import_selected"));
        dialog.set_default_response(Some(CANCEL));
        dialog.set_close_response(CANCEL);
        dialog.set_response_appearance(IMPORT, adw::ResponseAppearance::Suggested);
        // 还没有勾选任何游戏时"导入所选"点不动。
        // Import selected cannot be pressed while nothing is checked.
        dialog.set_response_enabled(IMPORT, false);
        let weak_content = content.downgrade();
        content.connect_selection_changed(glib::clone!(
            #[weak]
            dialog,
            move || {
                let any = weak_content
                    .upgrade()
                    .is_some_and(|content| !content.selected().is_empty());
                dialog.set_response_enabled(IMPORT, any);
            }
        ));

        let window = self.clone();
        let shown = dialog.clone();
        glib::spawn_future_local(async move {
            if shown.choose_future(Some(&window)).await == IMPORT {
                window.import_games(content.selected());
            }
        });
        dialog
    }

    /// 把 `paths` 逐个加进游戏库（已经在库里的跳过），然后在后台给新加的每个游戏找
    /// 一条元数据。
    ///
    /// Adds every one of `paths` to the library (skipping the ones already in)
    /// and then looks up one metadata entry for each new game in the
    /// background.
    fn import_games(&self, paths: Vec<PathBuf>) {
        let ids: Vec<i64> = paths
            .iter()
            .filter_map(|path| self.insert_game(path, None).ok())
            .collect();
        if ids.is_empty() {
            self.toast(&tr("add_exists"));
            return;
        }
        self.refresh_library();
        self.toast(&trf("batch_imported", &[&ids.len()]));
        self.auto_match(ids);
    }

    /// 给 `ids` 这些游戏各找一条元数据：按当前的来源搜名字，用搜到的第一条。在后台
    /// 一个接一个地做，每更新一个游戏库就刷新一次，全部做完弹一条提示。
    ///
    /// Looks up one metadata entry for each of the `ids` games: searches by
    /// name at the current source and takes the first hit. It runs in the
    /// background one game after another; the library refreshes as each one
    /// is updated, and a toast marks the end.
    fn auto_match(&self, ids: Vec<i64>) {
        // 客户端在借数据库的时候建好（token、标题语言都在里面），之后联网时不再
        // 占着数据库。
        //
        // The client is built while the database is borrowed (token and title
        // language are in there); the database is not held during the network
        // calls.
        let prepared = crate::db::with_shared(|db| {
            let source = meta::current(db);
            (
                Searcher::new(source, db),
                settings::get_bool(db, keys::VNDB_NSFW_HIDE, false),
                source == Source::Vndb,
            )
        });
        let Some((searcher, hide_nsfw, search_by_name)) = prepared else {
            return;
        };
        let window = send_weak(self);
        let done_window = window.clone();
        crate::http::run_async(
            move || {
                for game_id in ids {
                    // 游戏也许已经被移走；名字是空的就没什么可搜的。
                    //
                    // The game may be gone by now; an empty name is nothing to
                    // search for.
                    let query = crate::db::with_shared(|db| db.game_by_id(game_id).ok().flatten())
                        .flatten()
                        .map(|game| search_term(&game, search_by_name))
                        .filter(|query| !query.trim().is_empty());
                    let Some(query) = query else {
                        continue;
                    };
                    let Ok(mut entries) = searcher.search(&query, 1) else {
                        continue;
                    };
                    if entries
                        .pop()
                        .is_some_and(|entry| apply_metadata(game_id, &entry, hide_nsfw))
                    {
                        let window = window.clone();
                        crate::http::on_main(move || {
                            if let Some(window) = window.upgrade() {
                                window.refresh_library();
                            }
                        });
                    }
                }
            },
            move |()| {
                let Some(window) = done_window.upgrade() else {
                    return;
                };
                window.refresh_library();
                window.toast(&tr("batch_match_done"));
            },
        );
    }

    /// 打开给 `game_id` 这个游戏匹配元数据的对话框，返回弹出的那个对话框：按游戏的名字
    /// 搜一次，在结果里选定一条就写回游戏并关对话框。
    ///
    /// Opens the dialog that matches metadata for the game `game_id`, and
    /// returns the dialog it showed: a search starts from the game's name,
    /// and picking one of the results writes it into the game and closes the
    /// dialog.
    pub fn show_match_dialog(&self, game_id: i64) -> adw::AlertDialog {
        const CLOSE: &str = CANCEL;

        let pane = MatchPane::new();
        pane.set_hint(&tr("add_search_hint"));
        let dialog = adw::AlertDialog::builder()
            .heading(tr("match_meta"))
            .extra_child(&pane)
            .build();
        dialog.add_response(CLOSE, &tr("close"));
        dialog.set_default_response(Some(CLOSE));
        dialog.set_close_response(CLOSE);

        let Some(game) =
            crate::db::with_shared(|db| db.game_by_id(game_id).ok().flatten()).flatten()
        else {
            return dialog;
        };
        let by_name =
            crate::db::with_shared(|db| meta::current(db) == Source::Vndb).unwrap_or(true);
        pane.set_query(&search_term(&game, by_name));

        let matched_window = self.clone();
        let matched_dialog = dialog.clone();
        pane.connect_selected(glib::clone!(
            #[weak]
            matched_window,
            #[weak]
            matched_dialog,
            move |entry| {
                matched_window.apply_matched(game_id, &entry);
                matched_dialog.close();
            }
        ));

        // 对话框要有人等它的响应才会弹出；这里不关心结果是哪个按钮。
        //
        // Somebody has to wait for the dialog's response before it shows up;
        // which button ends it does not matter here.
        let window = self.clone();
        let shown = dialog.clone();
        glib::spawn_future_local(async move {
            shown.choose_future(Some(&window)).await;
        });
        pane.search();
        dialog
    }

    /// 把选定的元数据写回游戏，刷新游戏库和正显示着的详情页，并提示。
    ///
    /// Writes the picked metadata into the game, refreshes the library and
    /// the detail page being shown, and tells the user.
    fn apply_matched(&self, game_id: i64, entry: &MetaEntry) {
        let hide_nsfw =
            crate::db::with_shared(|db| settings::get_bool(db, keys::VNDB_NSFW_HIDE, false))
                .unwrap_or(false);
        if apply_metadata(game_id, entry, hide_nsfw) {
            self.refresh_library();
            if let Some(page) = self.visible_detail() {
                page.reload();
            }
            self.toast(&tr("meta_applied"));
        } else {
            self.toast(&tr("error"));
        }
    }

    // -------------------------------------------------------- selecting

    /// 进入或退出游戏库页的多选模式。进入后卡片左上角出现勾选框，标题栏换成批量操作。
    ///
    /// Enters or leaves selection mode on the library page. Entering puts a
    /// check box on every card and swaps the header bar for the batch
    /// actions.
    pub fn set_selecting(&self, selecting: bool) {
        self.imp().library_page.set_selecting(selecting);
    }

    /// 多选模式下勾选中的游戏的编号，从小到大；不在多选模式时是空表。
    ///
    /// Ids of the games checked in selection mode, in ascending order; an
    /// empty list when not in selection mode.
    pub fn selected_game_ids(&self) -> Vec<i64> {
        let page = &self.imp().library_page;
        if page.selecting() {
            page.selected_ids()
        } else {
            Vec::new()
        }
    }

    /// 对 `games` 执行多选模式下选的操作 `action`，返回弹出的确认对话框（不需要确认时
    /// 是 `None`）。删除存档和移出游戏库先弹确认对话框，而且不做正在运行的游戏；同步
    /// 存档直接在后台开始。没有游戏时只提示先选择。
    ///
    /// Runs `action`, chosen in selection mode, on `games`, and returns the
    /// confirmation dialog it showed (`None` when none was needed). Deleting
    /// saves and removing from the library ask for confirmation first and
    /// leave running games alone; syncing saves starts in the background
    /// right away. With nothing selected only a toast points that out.
    pub fn batch_operation(
        &self,
        games: Vec<Game>,
        action: BatchAction,
    ) -> Option<adw::AlertDialog> {
        if games.is_empty() {
            self.toast(&tr("batch_none"));
            return None;
        }
        // 收不回来的操作不碰正在运行的游戏：它的存档还在变，移出游戏库也会让计时器
        // 对着一个不存在的游戏收尾。
        //
        // Operations that cannot be taken back leave running games alone:
        // their saves are still changing, and removing one would leave the
        // tracker wrapping up a game that no longer exists.
        let (games, skipped) = if action.is_destructive() {
            let (kept, skipped): (Vec<Game>, Vec<Game>) = games
                .into_iter()
                .partition(|game| !self.is_running(game.id));
            (kept, skipped.len())
        } else {
            (games, 0)
        };
        if games.is_empty() {
            self.toast(&tr("game_running"));
            return None;
        }
        let count = games.len();
        let body = |key: &str| {
            let mut text = trf(key, &[&count]);
            if skipped > 0 {
                text.push('\n');
                text.push_str(&trf("batch_skipped_running", &[&skipped]));
            }
            text
        };
        let parent = self.imp().library_page.upcast_ref::<gtk::Widget>().clone();
        let window = self.clone();
        match action {
            BatchAction::Sync(direction) => {
                self.run_batch(
                    games,
                    match direction {
                        Direction::Upload => sync::BatchOp::Upload,
                        Direction::Download => sync::BatchOp::Download,
                    },
                );
                None
            }
            BatchAction::DeleteRemote => Some(confirm(
                &parent,
                &tr("batch_confirm_title"),
                &body("batch_del_cloud_body"),
                &tr("batch_del_cloud"),
                move || window.run_batch(games, sync::BatchOp::DeleteRemote),
            )),
            BatchAction::DeleteLocal => Some(confirm(
                &parent,
                &tr("batch_confirm_title"),
                &body("batch_del_local_body"),
                &tr("batch_del_local"),
                move || window.run_batch(games, sync::BatchOp::DeleteLocal),
            )),
            BatchAction::Remove => Some(confirm(
                &parent,
                &tr("batch_confirm_title"),
                &body("batch_remove_body"),
                &tr("batch_remove"),
                move || window.remove_games(&games),
            )),
        }
    }

    /// 在后台对 `games` 逐个执行 `op`，全部做完后刷新页面、退出多选模式并报告成败的
    /// 个数；有失败时提示条上的按钮可以打开同步日志。
    ///
    /// Runs `op` on every one of `games` in the background; when all are done
    /// the pages refresh, selection mode ends and the numbers of successes
    /// and failures are reported. With a failure the button on the toast
    /// opens the sync log.
    fn run_batch(&self, games: Vec<Game>, op: sync::BatchOp) {
        self.toast(&tr("sync_running"));
        let window = send_weak(self);
        sync::run_batch_async(games, op, move |result| {
            let Some(window) = window.upgrade() else {
                return;
            };
            window.finish_batch(result);
        });
    }

    /// 一次批量操作结束。A batch has finished.
    fn finish_batch(&self, result: sync::BatchResult) {
        self.refresh_library();
        self.refresh_stats();
        if let Some(page) = self.visible_detail() {
            page.reload();
        }
        self.set_selecting(false);
        let summary = trf("batch_done_fmt", &[&result.ok, &result.failed]);
        // 失败的原因在同步日志里，提示条上给出打开它的按钮。
        //
        // The reasons of failures are in the sync log; the toast gets the
        // button that opens it.
        if result.failed > 0 {
            self.toast_log(&summary);
        } else {
            self.toast(&summary);
        }
    }

    /// 把 `games` 移出游戏库，退出多选模式并报告。
    ///
    /// Removes `games` from the library, leaves selection mode and reports.
    fn remove_games(&self, games: &[Game]) {
        for game in games {
            self.remove_game(game.id);
        }
        self.set_selecting(false);
        self.toast(&trf("batch_done_fmt", &[&games.len(), &0]));
    }

    // ---------------------------------------------------------- missing

    /// 启动后检查每个游戏的路径还在不在；有不在的就弹一个模态对话框，问用户是保留
    /// 还是把它们移出游戏库。查路径要访问文件系统，放在后台线程做。
    ///
    /// After start-up, checks whether the path of every game still exists. If
    /// some are gone, one modal dialog asks whether to keep them or remove
    /// them from the library. Checking paths touches the file system, so it
    /// runs on a background thread.
    pub fn check_missing_games(&self) {
        let games: Vec<Game> = crate::db::with_shared(|db| db.list_games("", None, SortKey::Added))
            .and_then(Result::ok)
            .unwrap_or_default();
        if games.is_empty() {
            return;
        }
        let window = send_weak(self);
        crate::http::run_async(
            move || missing_games(games),
            move |missing| {
                let Some(window) = window.upgrade() else {
                    return;
                };
                if !missing.is_empty() {
                    window.show_missing_games_dialog(missing);
                }
            },
        );
    }

    /// 弹出"找不到 N 个游戏"的对话框（模态），返回弹出的那个对话框。
    ///
    /// "保留"是默认响应，回车和关闭都等于保留；"从游戏库移除"按危险操作的样式显示，
    /// 选它就把列出的游戏全部移出游戏库。返回对话框是为了能直接弹出它来测试，正常的
    /// 启动流程走 [`AppWindow::check_missing_games`]。
    ///
    /// Shows the modal "N games not found" dialog and returns the dialog it
    /// showed.
    ///
    /// "Keep" is the default response; Enter and closing count as keeping.
    /// "Remove from library" uses the destructive appearance and removes
    /// every listed game from the library. The dialog is returned so that it
    /// can be shown directly in a test; the normal start-up goes through
    /// [`AppWindow::check_missing_games`].
    pub fn show_missing_games_dialog(&self, missing: Vec<Game>) -> adw::AlertDialog {
        /// "保留"的响应名。Response name of "Keep".
        const KEEP: &str = "keep";
        /// "从游戏库移除"的响应名。Response name of "Remove from library".
        const REMOVE: &str = "remove";

        let dialog = adw::AlertDialog::builder()
            .heading(trf("missing_games_title", &[&missing.len()]))
            .body(missing_games_body(&missing))
            .body_use_markup(true)
            .build();
        dialog.add_response(KEEP, &tr("missing_games_keep"));
        dialog.add_response(REMOVE, &tr("missing_games_remove"));
        dialog.set_default_response(Some(KEEP));
        dialog.set_close_response(KEEP);
        dialog.set_response_appearance(REMOVE, adw::ResponseAppearance::Destructive);

        let ids: Vec<i64> = missing.iter().map(|game| game.id).collect();
        // 异步块拿对话框的一份引用，本函数还要把原对象交给调用方。
        // The async block gets its own reference to the dialog; this
        // function still hands the object to its caller.
        let shown = dialog.clone();
        let window = self.clone();
        glib::spawn_future_local(async move {
            if shown.choose_future(Some(&window)).await == REMOVE {
                for game_id in ids {
                    window.remove_game(game_id);
                }
            }
        });
        dialog
    }

    // ---------------------------------------------------------- refreshing

    /// 让游戏库页重新读数据库。
    /// Has the library page read the database again.
    pub fn refresh_library(&self) {
        self.imp().library_page.refresh();
    }

    /// 让统计页重新读数据库。
    /// Has the stats page read the database again.
    pub fn refresh_stats(&self) {
        self.imp().stats_page.refresh();
    }

    /// 导航栈顶上正显示着的详情页；不是详情页时为 `None`。
    ///
    /// The detail page on top of the navigation stack; `None` when the top
    /// is not one.
    fn visible_detail(&self) -> Option<DetailPage> {
        self.imp().nav.visible_page()?.downcast::<DetailPage>().ok()
    }

    /// 每 10 秒一次：刷新运行中游戏的会话时长；显示中的详情页是一个正在运行的游戏
    /// 时，它的累计时长也要跟着走。
    ///
    /// Every 10 seconds: refreshes the session length of the running games;
    /// when the detail page being shown belongs to a running game, its total
    /// time has to move along.
    fn heartbeat(&self) {
        self.imp().tracker.borrow().heartbeat();
        if let Some(page) = self.visible_detail()
            && self.is_running(page.game_id())
        {
            page.reload();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 打开进程共用的数据库（整个测试进程只做一次）。
    /// Opens the process-wide database (once for the whole test process).
    fn ensure_shared_database() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            crate::db::init_shared(":memory:").expect("open the shared database");
        });
    }

    #[test]
    fn detail_pages_are_tagged_per_game() {
        assert_eq!(detail_tag(7), "game-7");
        assert_eq!(detail_tag(0), "game-0");
    }

    #[test]
    fn launch_failures_pick_their_own_message() {
        // 文字取决于当前语言，所以和译文本身比，而不是和写死的句子比。
        // The wording depends on the current language, so it is compared
        // with the translation itself rather than with a fixed sentence.
        assert_eq!(
            launch_error_message(&LaunchError::AlreadyRunning),
            tr("game_running")
        );
        assert_eq!(
            launch_error_message(&LaunchError::PlayerNotFound { ons: true }),
            tr("ons_missing")
        );
        assert_eq!(
            launch_error_message(&LaunchError::PlayerNotFound { ons: false }),
            tr("player_missing")
        );
        // 进程拉不起来时带上原因，换行压成一行。
        // A spawn failure carries the reason, line breaks flattened.
        let message = launch_error_message(&LaunchError::SpawnFailed("first\nsecond".to_owned()));
        assert!(message.contains("first second"), "{message}");
        assert!(!message.contains('\n'), "{message}");
    }

    #[test]
    fn metadata_is_written_back_and_covers_follow_the_rules() {
        ensure_shared_database();
        let game = Game {
            path: "/tmp/kr2-metadata-test/game".to_owned(),
            name: "Folder Name".to_owned(),
            cover_path: "/tmp/kr2-metadata-test/old.jpg".to_owned(),
            ..Default::default()
        };
        // 句柄用完就放掉：apply_metadata 自己会去拿同一把锁，攥着句柄再调用它就把自己
        // 锁死了。
        // Let go of the handle right away: apply_metadata takes the same lock
        // itself, and holding it while calling it would deadlock the test.
        let game_id = {
            let db = crate::db::lock_shared().expect("the shared database");
            db.add_game(&game).expect("add the game")
        };
        let stored = || {
            crate::db::lock_shared()
                .expect("the shared database")
                .game_by_id(game_id)
                .expect("read the game")
                .expect("the game is still there")
        };

        let mut entry = MetaEntry {
            id: "v17".to_owned(),
            title: "Original".to_owned(),
            localized_title: "Localized".to_owned(),
            cover_url: "https://example.invalid/cover.jpg".to_owned(),
            rating: 8.5,
            ..Default::default()
        };
        assert!(apply_metadata(game_id, &entry, false));
        let updated = stored();
        // 名称取偏好语言的标题，VNDB 编号和评分写进去了。
        // The name is the localized title; the VNDB id and rating are in.
        assert_eq!(
            (updated.name.as_str(), updated.original_name.as_str()),
            ("Localized", "Original")
        );
        assert_eq!((updated.vndb_id.as_str(), updated.rating), ("v17", 8.5));
        // 封面换了地址，旧的文件路径被清掉。
        // The cover URL changed, so the old file path is gone.
        assert_eq!(updated.cover_url, entry.cover_url);
        assert!(updated.cover_path.is_empty(), "{}", updated.cover_path);

        // 敏感封面在"隐藏敏感封面"打开时整个去掉。
        // A sensitive cover is dropped entirely when hiding is on.
        entry.cover_sexual = 2;
        assert!(apply_metadata(game_id, &entry, true));
        let updated = stored();
        assert!(updated.cover_url.is_empty() && updated.cover_path.is_empty());
        // 同一条目在关闭隐藏时保留。The same entry is kept with hiding off.
        assert!(apply_metadata(game_id, &entry, false));
        let updated = stored();
        assert_eq!(updated.cover_url, entry.cover_url);

        // 游戏不在了就什么都不写。Nothing is written for a missing game.
        assert!(!apply_metadata(game_id + 1_000, &entry, false));

        crate::db::lock_shared()
            .expect("the shared database")
            .remove_game(game_id)
            .expect("remove the game");
    }
}
