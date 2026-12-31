// SPDX-License-Identifier: AGPL-3.0-only
//! 游戏详情页：大封面、标题、游玩状态、几行资料、简介和游玩记录；顶栏上是可以改的
//! 窗口参数和存档范围，封面下面是开始游戏和上传/下载存档。
//!
//! 页面是一个 `AdwNavigationPage`，由主窗口创建并推到导航栈上
//! （[`crate::ui::window::AppWindow::open_detail`]）。模板在 `ui/detail_page.ui`，控件是
//! 固定的：[`DetailPage::set_game`] 只往里填内容，不把控件重建一遍。
//!
//! 往控件里填内容的时候（`filling` 为真）它们发出的信号不再写回数据库，所以状态、
//! 窗口尺寸这些设置的信号处理都很短。页面需要主窗口时顺着控件树往上找
//! （[`ancestor_window`]），自己不存窗口的引用。
//!
//! 窗口很窄时（600sp 以下）封面栏和信息栏改成上下排列。断点属于主窗口，页面创建后
//! 用 [`DetailPage::attach_narrow_breakpoint`] 把要改的两个属性登记上去。
//!
//! Game detail page: the large cover, the title, the play status, a few facts,
//! the description and the sessions; the header bar edits the window options
//! and the save scope, and below the cover sit the play button and
//! upload/download saves.
//!
//! The page is an `AdwNavigationPage`;
//! [`crate::ui::window::AppWindow::open_detail`] creates it and pushes it
//! onto the navigation stack. The template is `ui/detail_page.ui` and its
//! widgets are fixed: [`DetailPage::set_game`] only fills in content instead
//! of rebuilding them.
//!
//! While content is being filled in (`filling` is set), signals of the
//! widgets are not written back to the database, which keeps the handlers
//! for status and window options short. When the page needs the main window
//! it looks for it up the widget tree ([`ancestor_window`]) and keeps no
//! reference to it itself.
//!
//! On narrow windows (below 600sp) the cover column and the info column
//! stack vertically. The breakpoint belongs to the main window; a new page
//! registers the two properties to change with
//! [`DetailPage::attach_narrow_breakpoint`].

use adw::prelude::*;
use glib::subclass::types::ObjectSubclassIsExt;
use gtk::glib;

use crate::cover::CoverCache;
use crate::i18n::{tr, trf};
use crate::launcher;
use crate::model::{Game, GameEngine, Session};
use crate::sync::Direction;
use crate::ui::common::{
    CoverSource, ancestor_window, confirm, cover_source, display_name, format_date_time,
    format_duration, format_playtime, row_label, send_weak, store_cover_path, string_list,
    update_game,
};

/// 窗口尺寸允许的范围（像素）。Range allowed for the window size, in pixels.
const MIN_WINDOW_SIDE: i32 = 320;
/// 最大边长。Largest side.
const MAX_WINDOW_SIDE: i32 = 7680;
/// 数值按钮每按一下加减多少（像素）。Step of the spin buttons, in pixels.
const WINDOW_STEP: f64 = 10.0;

/// 详情页最多列出多少条游玩记录。How many sessions the page lists at most.
const SESSION_LIMIT: i32 = 10;

/// 没有设置或没有数据时显示的占位符。Shown when a value is unset.
const NONE: &str = "-";

/// 游戏实际启动时用的窗口尺寸：自己设了就用它（0 表示没设），否则用默认值 `default`。
///
/// The window size the game starts with: its own when it has one (0 means
/// none), otherwise the default.
fn effective_window_size(game: &Game, default: (i32, i32)) -> (i32, i32) {
    if game.win_w > 0 && game.win_h > 0 {
        (game.win_w, game.win_h)
    } else {
        default
    }
}

/// 评分那一行：`"★ 8.42 / 10 (1234)"`，没有评分时是 `"-"`。
///
/// The rating line: `"★ 8.42 / 10 (1234)"`, or `"-"` without a rating.
fn rating_text(rating: f64, votecount: i32) -> String {
    if rating > 0.0 {
        format!("★ {rating:.2} / 10 ({votecount})")
    } else {
        NONE.to_owned()
    }
}

/// 推定时长那一行（分钟转成秒，交给 [`format_playtime`]），没有时是 `"-"`。
///
/// The length line (minutes as seconds, through [`format_playtime`]), or
/// `"-"` without one.
fn length_text(minutes: i32) -> String {
    if minutes > 0 {
        format_playtime(i64::from(minutes) * 60)
    } else {
        NONE.to_owned()
    }
}

/// 累计时长和上次游玩合成的一段文字；`running_seconds` 是当前这一局已经玩了多久，
/// 加在累计时长上。
///
/// Total time and last played in one piece of text; `running_seconds` is how
/// long the current run has lasted, added on top of the total.
fn time_text(game: &Game, running_seconds: i64) -> String {
    let last_played = if game.last_played > 0 {
        format_date_time(game.last_played)
    } else {
        tr("never")
    };
    format!(
        "{}  {} · {}  {}",
        tr("total_playtime"),
        format_playtime(game.total_seconds + running_seconds),
        tr("last_played"),
        last_played
    )
}

/// 一条游玩记录：`"开始 → 结束   ·   时长"`，还没结束的那局结束时间写作 `"…"`。
///
/// One session: `"start → end   ·   length"`; a session that is still
/// running has `"…"` for its end.
fn session_text(session: &Session) -> String {
    let end = if session.ended_at > 0 {
        format_date_time(session.ended_at)
    } else {
        "…".to_owned()
    };
    format!(
        "{} → {end}   ·   {}",
        format_date_time(session.started_at),
        format_duration(session.seconds)
    )
}

mod imp {
    use std::cell::{Cell, RefCell};

    use adw::subclass::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild, glib};

    use super::*;
    use crate::ui::cover::Cover;

    /// 详情页的实例数据。带 `#[template_child]` 的字段对应 `ui/detail_page.ui` 里的
    /// 同名 `id`。
    ///
    /// Instance data of the detail page. The `#[template_child]` fields match
    /// the ids of the same name in `ui/detail_page.ui`.
    #[derive(Default, CompositeTemplate)]
    #[template(file = "../../ui/detail_page.ui")]
    pub struct DetailPage {
        #[template_child]
        pub site_link: TemplateChild<gtk::LinkButton>,
        #[template_child]
        pub match_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub window_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub window_size_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub width_spin: TemplateChild<gtk::SpinButton>,
        #[template_child]
        pub height_spin: TemplateChild<gtk::SpinButton>,
        #[template_child]
        pub fullscreen_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub fullscreen_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub scope_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub scope_view: TemplateChild<gtk::TextView>,
        #[template_child]
        pub scope_apply: TemplateChild<gtk::Button>,
        #[template_child]
        pub remove_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub top_row: TemplateChild<gtk::Box>,
        #[template_child]
        pub cover_column: TemplateChild<gtk::Box>,
        #[template_child]
        pub cover: TemplateChild<Cover>,
        #[template_child]
        pub play_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub upload_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub download_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub running_dot: TemplateChild<gtk::Label>,
        #[template_child]
        pub name_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub original_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub status_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub status: TemplateChild<gtk::DropDown>,
        #[template_child]
        pub engine_key: TemplateChild<gtk::Label>,
        #[template_child]
        pub engine_value: TemplateChild<gtk::Label>,
        #[template_child]
        pub developer_key: TemplateChild<gtk::Label>,
        #[template_child]
        pub developer_value: TemplateChild<gtk::Label>,
        #[template_child]
        pub released_key: TemplateChild<gtk::Label>,
        #[template_child]
        pub released_value: TemplateChild<gtk::Label>,
        #[template_child]
        pub rating_key: TemplateChild<gtk::Label>,
        #[template_child]
        pub rating_value: TemplateChild<gtk::Label>,
        #[template_child]
        pub length_key: TemplateChild<gtk::Label>,
        #[template_child]
        pub length_value: TemplateChild<gtk::Label>,
        #[template_child]
        pub time_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub description_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub sessions_heading: TemplateChild<gtk::Label>,
        #[template_child]
        pub sessions_list: TemplateChild<gtk::ListBox>,
        /// 页面显示的游戏。The game the page shows.
        pub game: RefCell<Option<Game>>,
        /// 游戏是否正在运行。Whether the game is running.
        pub running: Cell<bool>,
        /// 正在往控件里填内容：这时它们的信号不该写回数据库。
        /// Content is being filled in; their signals must not reach the
        /// database now.
        pub filling: Cell<bool>,
        /// 这个游戏的封面正在后台下载。The cover is being downloaded.
        pub cover_loading: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DetailPage {
        // 必须与 ui/detail_page.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/detail_page.ui.
        const NAME: &'static str = "Kr2DetailPage";
        type Type = super::DetailPage;
        type ParentType = adw::NavigationPage;

        fn class_init(klass: &mut Self::Class) {
            Cover::static_type();
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for DetailPage {
        fn constructed(&self) {
            // 先让父类完成构造，模板里的子控件之后才可用。
            // Let the parent finish constructing first; the template children
            // only exist afterwards.
            self.parent_constructed();
            let obj = self.obj();

            // 需要翻译的文字都在这里设置，模板文件本身不含译文。
            // Every translated string is set here; the template holds none.
            self.window_button.set_label(&tr("window_options"));
            self.scope_button.set_label(&tr("save_patterns"));
            self.remove_button
                .set_tooltip_text(Some(&tr("remove_game")));
            self.window_size_label.set_label(&tr("window_size"));
            self.width_spin.set_tooltip_text(Some(&tr("window_width")));
            self.height_spin
                .set_tooltip_text(Some(&tr("window_height")));
            self.fullscreen_label.set_label(&tr("fullscreen"));
            self.scope_apply.set_label(&tr("apply"));
            self.play_button.set_label(&tr("play"));
            self.upload_button.set_label(&tr("upload_saves"));
            self.download_button.set_label(&tr("download_saves"));
            self.status_label.set_label(&tr("status_label"));
            self.engine_key.set_label(&tr("engine_label"));
            self.developer_key.set_label(&tr("developer"));
            self.released_key.set_label(&tr("released"));
            self.rating_key.set_label(&tr("rating"));
            self.length_key.set_label(&tr("length"));
            self.sessions_heading.set_label(&tr("sessions"));

            // 数值按钮的范围和步长；下拉框的选项。
            // Range and step of the spin buttons; options of the drop-down.
            let adjustment = gtk::Adjustment::new(
                1280.0,
                f64::from(MIN_WINDOW_SIDE),
                f64::from(MAX_WINDOW_SIDE),
                WINDOW_STEP,
                WINDOW_STEP * 10.0,
                0.0,
            );
            self.width_spin.set_adjustment(&adjustment);
            let adjustment = gtk::Adjustment::new(
                720.0,
                f64::from(MIN_WINDOW_SIDE),
                f64::from(MAX_WINDOW_SIDE),
                WINDOW_STEP,
                WINDOW_STEP * 10.0,
                0.0,
            );
            self.height_spin.set_adjustment(&adjustment);
            self.status.set_model(Some(&string_list(&[
                "status_0", "status_1", "status_2", "status_3",
            ])));

            // 外层叠层限住显示区；完整原图等比放进去，不在解码时裁剪。
            // The outer overlay bounds the frame; fit the entire image
            // proportionally without cropping at decode time.
            self.cover.set_request_size(1, 1);
            self.cover.set_content_fit(gtk::ContentFit::Contain);

            // 开始游戏、上传、下载都要经过主窗口（它持有计时器，提示条也从它发出）。
            // Play, upload and download all go through the main window (it
            // owns the tracker, and toasts are shown from it).
            self.play_button.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    let Some(obj) = obj else {
                        return;
                    };
                    let (Some(window), Some(game)) = (ancestor_window(&obj), obj.game()) else {
                        return;
                    };
                    window.launch_game(&game);
                }
            ));
            for (button, direction) in [
                (&self.upload_button, Direction::Upload),
                (&self.download_button, Direction::Download),
            ] {
                button.connect_clicked(glib::clone!(
                    #[weak_allow_none]
                    obj,
                    move |_| {
                        let Some(obj) = obj else {
                            return;
                        };
                        let (Some(window), Some(game)) = (ancestor_window(&obj), obj.game()) else {
                            return;
                        };
                        window.sync_saves(&game, direction);
                    }
                ));
            }

            // 状态：填内容时触发的信号不算用户操作。
            // Status: a signal fired while filling in content is not the
            // user's doing.
            self.status.connect_selected_notify(glib::clone!(
                #[weak_allow_none]
                obj,
                move |status| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if obj.imp().filling.get() {
                        return;
                    }
                    let game_id = obj.game_id();
                    let status = status.selected() as i32;
                    update_game(game_id, |game| game.status = status);
                }
            ));

            // 窗口尺寸：一改就保存。
            // Window size: saved as soon as it changes.
            let save_width = glib::clone!(
                #[weak_allow_none]
                obj,
                move |spin: &gtk::SpinButton| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if obj.imp().filling.get() {
                        return;
                    }
                    let game_id = obj.game_id();
                    let width = spin.value() as i32;
                    update_game(game_id, |game| game.win_w = width);
                }
            );
            self.width_spin.connect_value_changed(save_width);
            let save_height = glib::clone!(
                #[weak_allow_none]
                obj,
                move |spin: &gtk::SpinButton| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if obj.imp().filling.get() {
                        return;
                    }
                    let game_id = obj.game_id();
                    let height = spin.value() as i32;
                    update_game(game_id, |game| game.win_h = height);
                }
            );
            self.height_spin.connect_value_changed(save_height);

            // 全屏开关。state-set 只在用户拨动时发出，所以不用看 filling。
            // Fullscreen switch. state-set is only emitted when the user
            // flips it, so filling needs no check here.
            self.fullscreen_switch.connect_state_set(glib::clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, state| {
                    let game_id = obj.game_id();
                    update_game(game_id, |game| game.fullscreen = i32::from(state));
                    glib::Propagation::Proceed
                }
            ));

            // 存档范围：点"应用"才保存。
            // Save scope: saved only on "Apply".
            self.scope_apply.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    let Some(obj) = obj else {
                        return;
                    };
                    let buffer = obj.imp().scope_view.buffer();
                    let (start, end) = buffer.bounds();
                    let patterns = buffer.text(&start, &end, false).to_string();
                    update_game(obj.game_id(), |game| game.save_patterns = patterns);
                    if let Some(window) = ancestor_window(&obj) {
                        window.toast(&tr("ok"));
                    }
                }
            ));

            // 重新匹配元数据：打开搜索对话框，选定的条目由主窗口写回。
            //
            // Matching metadata again opens the search dialog; the main
            // window writes the picked entry back.
            self.match_button.set_tooltip_text(Some(&tr("match_meta")));
            self.match_button.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    let Some(obj) = obj else {
                        return;
                    };
                    let (Some(window), Some(game)) = (ancestor_window(&obj), obj.game()) else {
                        return;
                    };
                    window.show_match_dialog(game.id);
                }
            ));

            // 移除：先确认。Remove: after a confirmation.
            self.remove_button.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    let Some(obj) = obj else {
                        return;
                    };
                    let title = obj
                        .game()
                        .map(|game| display_name(&game))
                        .unwrap_or_default();
                    confirm(
                        obj.upcast_ref(),
                        &tr("confirm"),
                        &trf("confirm_remove", &[&title]),
                        &tr("remove"),
                        glib::clone!(
                            #[weak_allow_none]
                            obj,
                            move || {
                                let Some(obj) = obj else {
                                    return;
                                };
                                let Some(window) = ancestor_window(&obj) else {
                                    return;
                                };
                                window.remove_game(obj.game_id());
                            }
                        ),
                    );
                }
            ));
        }
    }

    impl WidgetImpl for DetailPage {}
    impl NavigationPageImpl for DetailPage {}
}

glib::wrapper! {
    /// 一个游戏的详情页。The detail page of one game.
    pub struct DetailPage(ObjectSubclass<imp::DetailPage>)
        @extends adw::NavigationPage, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl DetailPage {
    /// 创建一个空的详情页，随后要调用 [`DetailPage::set_game`]。
    ///
    /// Creates an empty detail page; call [`DetailPage::set_game`] next.
    pub(crate) fn new() -> Self {
        glib::Object::builder().build()
    }

    /// 页面显示的游戏编号；还没填入游戏时为 0。
    /// Id of the game on the page; 0 before one is set.
    pub(crate) fn game_id(&self) -> i64 {
        self.imp().game.borrow().as_ref().map_or(0, |game| game.id)
    }

    /// 页面显示的游戏。The game on the page.
    pub(crate) fn game(&self) -> Option<Game> {
        self.imp().game.borrow().clone()
    }

    /// 显示 `game`，填满页面上的全部内容。
    ///
    /// Fills the whole page with `game`.
    pub(crate) fn set_game(&self, game: &Game) {
        let imp = self.imp();
        let shown = imp.game.borrow().clone();
        imp.filling.set(true);
        *imp.game.borrow_mut() = Some(game.clone());

        let title = display_name(game);
        // 导航栈顶部的标题用导航页自己的 title 属性。
        // The title at the top of the stack is the navigation page's own.
        self.set_title(&title);
        imp.name_label.set_label(&title);
        imp.original_label.set_label(&game.original_name);
        imp.original_label
            .set_visible(!game.original_name.is_empty() && game.original_name != game.name);

        // 只有有效的 VNDB 编号才有站点链接。
        // Only a valid VNDB id gets a link.
        let uri = crate::meta::page_url(&game.vndb_id);
        imp.site_link.set_visible(!uri.is_empty());
        imp.site_link.set_uri(&uri);
        imp.site_link.set_label(&tr("open_vndb"));

        imp.status
            .set_selected(u32::try_from(game.status).unwrap_or(0).min(3));
        let default = crate::db::with_shared(crate::settings::default_window_size)
            .unwrap_or(crate::settings::DEFAULT_WINDOW_SIZE);
        let (width, height) = effective_window_size(game, default);
        imp.width_spin
            .set_value(f64::from(width.clamp(MIN_WINDOW_SIDE, MAX_WINDOW_SIDE)));
        imp.height_spin
            .set_value(f64::from(height.clamp(MIN_WINDOW_SIDE, MAX_WINDOW_SIDE)));
        imp.fullscreen_switch.set_state(game.fullscreen != 0);

        // 存档范围：没设置过时把默认范围显示出来，省得用户面对一个空框。
        // Save scope: the default scope is shown when none is set, so the
        // user does not face an empty box.
        let patterns = if game.save_patterns.is_empty() {
            crate::sync::default_patterns(game)
        } else {
            game.save_patterns.clone()
        };
        imp.scope_view.buffer().set_text(&patterns);

        // 几行资料。A few facts.
        let engine = game
            .engine_kind()
            .unwrap_or_else(|| launcher::detect_engine(&game.path));
        // ONS 脚本用 savedir 指定的存档目录没有固定名字，只能手工加进范围。
        // A save folder named by an ONS script's savedir has no fixed name
        // and has to be added to the scope by hand.
        imp.scope_button
            .set_tooltip_text(Some(&tr(if engine == GameEngine::Ons {
                "save_patterns_ons_hint"
            } else {
                "save_patterns_hint"
            })));
        imp.engine_value.set_label(&tr(match engine {
            GameEngine::Kiri => "engine_kiri",
            GameEngine::Ons => "engine_ons",
        }));
        imp.developer_value.set_label(if game.developer.is_empty() {
            NONE
        } else {
            &game.developer
        });
        imp.developer_value.set_tooltip_text(Some(&game.developer));
        imp.released_value.set_label(if game.released.is_empty() {
            NONE
        } else {
            &game.released
        });
        imp.rating_value
            .set_label(&rating_text(game.rating, game.votecount));
        imp.length_value
            .set_label(&length_text(game.length_minutes));
        imp.time_label.set_label(&time_text(
            game,
            if imp.running.get() {
                self.running_seconds()
            } else {
                0
            },
        ));

        let placeholder = tr("description_none");
        imp.description_label
            .set_label(if game.description.is_empty() {
                &placeholder
            } else {
                &game.description
            });

        // 游玩记录。Sessions.
        while let Some(row) = imp.sessions_list.first_child() {
            imp.sessions_list.remove(&row);
        }
        let sessions: Vec<Session> =
            crate::db::with_shared(|db| db.sessions_for_game(game.id, SESSION_LIMIT))
                .and_then(Result::ok)
                .unwrap_or_default();
        if sessions.is_empty() {
            let empty = row_label(&tr("no_sessions"));
            empty.add_css_class("dim-label");
            imp.sessions_list.append(&empty);
        } else {
            for session in &sessions {
                let label = row_label(&session_text(session));
                label.add_css_class("monospace");
                imp.sessions_list.append(&label);
            }
        }
        imp.filling.set(false);

        // 封面。同一个游戏、封面相关字段也没变、而且封面正在下载：让它下完。
        // The cover. Same game, cover fields unchanged, download running:
        // let it finish.
        let downloading = imp.cover_loading.get()
            && shown.as_ref().is_some_and(|shown| {
                shown.id == game.id
                    && shown.cover_path == game.cover_path
                    && shown.cover_url == game.cover_url
            });
        if downloading {
            return;
        }
        imp.cover_loading.set(false);
        let covers = self.cover_cache();
        match cover_source(game, &covers) {
            CoverSource::File(path) => imp.cover.set_path(Some(&path)),
            CoverSource::None => imp.cover.set_path(None),
            CoverSource::Download(url) => {
                imp.cover.set_path(None);
                imp.cover_loading.set(true);
                let game_id = game.id;
                let this = send_weak(self);
                let request = url.clone();
                covers.fetch_async(&request, move |path| {
                    // 回调跨线程，只有弱引用；回到界面线程后再升级。
                    // The callback crossed threads with a weak reference
                    // only; upgrade it now that we are back on the UI thread.
                    let Some(this) = this.upgrade() else {
                        return;
                    };
                    this.imp().cover_loading.set(false);
                    // 下载失败：封面留空，下次打开页面时再试。
                    // Download failed: the cover stays empty and opening the
                    // page again retries.
                    let Some(path) = path else {
                        return;
                    };
                    match store_cover_path(game_id, &url, &path) {
                        Some(updated) => this.set_game(&updated),
                        // 游戏已被移除，或者地址换了：直接显示，不写数据库。
                        // The game is gone or the URL changed: show it
                        // without touching the database.
                        None => this.imp().cover.set_path(Some(&path.to_string_lossy())),
                    }
                });
            }
        }
    }

    /// 标记游戏是否在运行：按钮文字和名称旁的圆点跟着变。
    ///
    /// Marks whether the game is running; the play button text and the dot
    /// beside the name follow.
    pub(crate) fn set_running(&self, running: bool) {
        let imp = self.imp();
        imp.running.set(running);
        imp.running_dot.set_visible(running);
        imp.play_button
            .set_label(&tr(if running { "playing" } else { "play" }));
    }

    /// 把主窗口的"窄窗口"断点接到页面上：窗口窄于 600sp 时上半部改成上下排列，封面
    /// 栏居中。断点挂在主窗口上，页面创建之后调用。
    ///
    /// Hooks the page up to the "narrow window" breakpoint of the main
    /// window: below 600sp the top row stacks vertically and the cover
    /// column centres itself. The breakpoint lives on the main window;
    /// called once the page has been created.
    pub(crate) fn attach_narrow_breakpoint(&self, breakpoint: &adw::Breakpoint) {
        let imp = self.imp();
        // 断点的 setter 要的是属性自己类型的 glib::Value，字符串不行。
        // A breakpoint setter needs a glib::Value of the property's own
        // type; a string does not do.
        let vertical = glib::value::ToValue::to_value(&gtk::Orientation::Vertical);
        breakpoint.add_setter(&*imp.top_row, "orientation", Some(&vertical));
        let centered = glib::value::ToValue::to_value(&gtk::Align::Center);
        breakpoint.add_setter(&*imp.cover_column, "halign", Some(&centered));
    }

    /// 重新从数据库读出游戏并填满页面；页面显示的不是 `game_id` 时什么都不做。
    ///
    /// Reads the game from the database again and refills the page; does
    /// nothing when the page shows another game than `game_id`.
    pub(crate) fn refresh_if_showing(&self, game_id: i64) {
        if self.game_id() != game_id {
            return;
        }
        self.reload();
    }

    /// 重新从数据库读出游戏并填满页面。游戏已经不在库里时不再改任何内容。
    ///
    /// Reads the game from the database again and refills the page. Nothing
    /// is touched once the game is gone from the library.
    pub(crate) fn reload(&self) {
        let Some(game) = crate::db::with_shared(|db| db.game_by_id(self.game_id()))
            .and_then(Result::ok)
            .flatten()
        else {
            return;
        };
        let running = ancestor_window(self).is_some_and(|window| window.is_running(game.id));
        self.imp().running.set(running);
        self.set_game(&game);
        self.set_running(running);
    }

    /// 当前这一局已经玩了多久（秒）；没在运行时为 0。
    ///
    /// How long the current run has lasted, in seconds; 0 when not running.
    fn running_seconds(&self) -> i64 {
        ancestor_window(self).map_or(0, |window| window.current_seconds(self.game_id()))
    }

    /// 主窗口的封面缓存；页面还不在窗口的控件树里时用一个指向默认目录的。
    ///
    /// The cover cache of the main window; one on the default directory
    /// while the page is not in a window's widget tree yet.
    fn cover_cache(&self) -> CoverCache {
        ancestor_window(self).map_or_else(CoverCache::new, |window| window.covers().clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_size_falls_back_to_the_default_only_when_unset() {
        let mut game = Game::default();
        assert_eq!(effective_window_size(&game, (640, 480)), (1280, 720));
        game.win_w = 0;
        game.win_h = 480;
        // 只有一边是 0 也算没设。One zero side already means unset.
        assert_eq!(effective_window_size(&game, (640, 480)), (640, 480));
        game.win_w = 800;
        assert_eq!(effective_window_size(&game, (640, 480)), (800, 480));
    }

    #[test]
    fn facts_show_a_dash_without_data() {
        assert_eq!(rating_text(0.0, 0), "-");
        assert_eq!(rating_text(8.456, 1234), "★ 8.46 / 10 (1234)");
        assert_eq!(length_text(0), "-");
        // 分钟转成秒之后是小时（时长文字取决于语言，只确认不等于占位符）。
        // Minutes as seconds come out as hours (the wording depends on the
        // language; only the absence of the placeholder is checked).
        assert_ne!(length_text(120), "-");
    }

    #[test]
    fn sessions_name_their_end_or_stay_open() {
        let mut session = Session {
            started_at: 1_700_000_000,
            seconds: 3_725,
            ..Default::default()
        };
        // 还没结束。Still running.
        assert!(
            session_text(&session).contains("→ …   ·"),
            "{}",
            session_text(&session)
        );
        session.ended_at = session.started_at + session.seconds;
        let text = session_text(&session);
        // 开始和结束都是同一个本地时间的写法。Start and end use the same
        // local time format.
        assert!(
            text.contains(&format_date_time(session.started_at)),
            "{text}"
        );
        assert!(text.contains(&format_date_time(session.ended_at)), "{text}");
        assert!(!text.contains('…'), "{text}");
    }
}
