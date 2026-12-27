// SPDX-License-Identifier: AGPL-3.0-only
//! 游戏卡片：封面、名称、一行"评分 · 时长"，以及打开详情页的信息按钮；游戏运行中时
//! 名称前面亮一个小绿点。卡片是游戏库网格（GtkFlowBox）的一个子项。
//!
//! 模板在 `ui/game_card.ui`。卡片只负责显示一个游戏（[`crate::model::Game`]）：双击
//! 启动游戏的逻辑在游戏库页面（它收到 GtkFlowBox 的 `child-activated` 信号），信息
//! 按钮则直接请主窗口打开详情页。
//!
//! 封面先看本地缓存文件；文件丢了但数据库里记得下载地址，就在后台重新下载一次，
//! 下载完把新的路径写回数据库（`store_cover_path`）。下载期间如果网格刷新、同一
//! 张卡片重新填入同一个游戏，这次下载不被打断。
//!
//! 多选模式下封面的左上角有一个勾选框，点卡片的任何一处都切换勾选，并把结果告诉
//! 游戏库页（`GameCard::connect_toggled`）。双击启动游戏在这时不起作用。
//!
//! Game card: the cover, the name, a line "rating · playtime" and an info
//! button that opens the detail page; while the game is running a small green
//! dot lights up in front of the name. The card is one child of the library
//! grid (GtkFlowBox).
//!
//! The template is `ui/game_card.ui`. A card only displays one game
//! ([`crate::model::Game`]): starting a game by double click lives in the
//! library page (which receives the `child-activated` signal of the
//! GtkFlowBox), and the info button asks the main window to open the detail
//! page.
//!
//! The cover comes from the cached file first; if the file is gone but the
//! download URL is still in the database, it is downloaded again in the
//! background and the new path is written back (`store_cover_path`). If the
//! grid refreshes while the download runs and the same card is filled with
//! the same game again, the download is not interrupted.
//!
//! In selection mode a check box sits in the top left of the cover; a click
//! anywhere on the card toggles it and tells the library page
//! (`GameCard::connect_toggled`). Double clicking no longer starts the
//! game then.

use glib::subclass::types::ObjectSubclassIsExt;
use gtk::glib;

use gtk::prelude::*;

use crate::cover::CoverCache;
use crate::model::Game;
use crate::ui::common::{
    CoverSource, cover_source, display_name, format_playtime, send_weak, store_cover_path,
};

mod imp {
    use gtk::prelude::*;
    use std::cell::{Cell, RefCell};

    use adw::subclass::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild, glib};

    use crate::i18n::tr;
    use crate::model::Game;
    use crate::ui::common::{Handler, ancestor_window};
    use crate::ui::cover::Cover;

    /// 游戏卡片的实例数据。带 `#[template_child]` 的字段对应 `ui/game_card.ui` 里的
    /// 同名 `id`。
    ///
    /// Instance data of the game card. The `#[template_child]` fields match
    /// the ids of the same name in `ui/game_card.ui`.
    #[derive(Default, CompositeTemplate)]
    #[template(file = "../../ui/game_card.ui")]
    pub struct GameCard {
        #[template_child]
        pub cover_overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub cover: TemplateChild<Cover>,
        #[template_child]
        pub check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub running_dot: TemplateChild<gtk::Label>,
        #[template_child]
        pub name: TemplateChild<gtk::Label>,
        #[template_child]
        pub info_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub meta: TemplateChild<gtk::Label>,
        /// 卡片当前显示的游戏。The game currently shown.
        pub game: RefCell<Option<Game>>,
        /// 游戏是否正在运行。Whether the game is running.
        pub running: Cell<bool>,
        /// 这个游戏的封面正在后台下载。The cover is being downloaded.
        pub cover_loading: Cell<bool>,
        /// 游戏库页处在多选模式。The library page is in selection mode.
        pub selecting: Cell<bool>,
        /// 这张卡片被勾选了。The card is checked.
        pub selected: Cell<bool>,
        /// 勾选变了时要调的函数，参数是新的勾选状态。
        /// The function to call when the check changes, with its new state.
        pub toggled_handler: Handler<dyn Fn(bool)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GameCard {
        // 必须与 ui/game_card.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/game_card.ui.
        const NAME: &'static str = "Kr2GameCard";
        type Type = super::GameCard;
        type ParentType = gtk::FlowBoxChild;

        fn class_init(klass: &mut Self::Class) {
            Cover::static_type();
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for GameCard {
        fn constructed(&self) {
            // 先让父类完成构造，模板里的子控件之后才可用。
            // Let the parent finish constructing first; the template children
            // only exist afterwards.
            self.parent_constructed();
            let obj = self.obj();

            // 外层封面框固定尺寸；完整原图在框内等比缩小，小图不放大。
            // The outer frame sets the size; fit the whole image inside it
            // without upscaling small covers.
            self.cover.set_request_size(1, 1);
            self.cover.set_content_fit(gtk::ContentFit::ScaleDown);

            // 需要翻译的文字在这里设置，模板文件本身不含译文。
            // Translated text is set here; the template holds none.
            self.info_button.set_tooltip_text(Some(&tr("game_details")));

            // 信息按钮打开详情页。主窗口顺着控件树往上找。
            // The info button opens the detail page. The main window is
            // looked for up the widget tree.
            self.info_button.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    let Some(obj) = obj else {
                        return;
                    };
                    let (Some(window), Some(game)) = (ancestor_window(&obj), obj.game()) else {
                        return;
                    };
                    window.open_detail(&game);
                }
            ));

            // 多选模式下，点卡片的任何一处都是切换勾选。手势放在捕获阶段：它先于卡片
            // 里面的按钮和网格自己的点击处理拿到事件，处理完就拦下，别处不再响应。
            //
            // In selection mode a click anywhere on the card toggles the
            // check. The gesture sits in the capture phase: it gets the event
            // before the buttons inside the card and the grid's own click
            // handling, and stops it afterwards so that nobody else reacts.
            let gesture = gtk::GestureClick::new();
            gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
            // 按下时先把这一下"认领"下来：之后松开的事件只交给这个手势，卡片里面的
            // 控件和网格都收不到，一次点击就不会被算两次。
            //
            // On press the touch is "claimed": the release is handed to this
            // gesture only; neither the widgets inside the card nor the grid
            // get it, so one click is not counted twice.
            gesture.connect_pressed(glib::clone!(
                #[weak_allow_none]
                obj,
                move |gesture, _, _, _| {
                    if obj.is_some_and(|obj| obj.selecting()) {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    }
                }
            ));
            gesture.connect_released(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_, _, _, _| {
                    if let Some(obj) = obj
                        && obj.selecting()
                    {
                        obj.set_selected(!obj.is_selected());
                    }
                }
            ));
            obj.add_controller(gesture);
        }
    }

    impl WidgetImpl for GameCard {}
    impl FlowBoxChildImpl for GameCard {}
}

glib::wrapper! {
    /// 游戏库网格里的一张卡片。One card of the library grid.
    pub struct GameCard(ObjectSubclass<imp::GameCard>)
        @extends gtk::FlowBoxChild, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl GameCard {
    /// 为 `game` 创建一张卡片。Creates a card for `game`.
    pub fn new(game: &Game, running: bool, covers: &CoverCache) -> Self {
        let card: Self = glib::Object::builder().build();
        card.set_game(game, running, covers);
        card
    }

    /// 卡片上显示的游戏。The game on the card.
    pub fn game(&self) -> Option<Game> {
        self.imp().game.borrow().clone()
    }

    /// 显示 `game`。`covers` 用来在封面文件丢失时重新下载。
    ///
    /// Shows `game`. `covers` re-downloads the cover when its file is gone.
    pub(crate) fn set_game(&self, game: &Game, running: bool, covers: &CoverCache) {
        let imp = self.imp();
        let shown = imp.game.borrow().clone();

        // 同一个游戏、封面相关字段也没变、而且封面正在下载：让它下完，不重新开始。
        // Same game, cover fields unchanged, cover download in progress:
        // let it finish instead of starting over.
        let downloading = imp.cover_loading.get()
            && shown.as_ref().is_some_and(|shown| {
                shown.id == game.id
                    && shown.cover_path == game.cover_path
                    && shown.cover_url == game.cover_url
            });
        *imp.game.borrow_mut() = Some(game.clone());
        imp.running.set(running);
        imp.running_dot.set_visible(running);

        let title = display_name(game);
        imp.name.set_label(&title);
        // 名称被省略时鼠标停上去能看到全文。
        // The full name is available as a tooltip when it got ellipsized.
        imp.name.set_tooltip_text(Some(&title));
        imp.meta.set_label(&meta_text(game));

        if downloading {
            return;
        }
        imp.cover_loading.set(false);
        let source = cover_source(game, covers);
        if let CoverSource::File(path) = &source {
            imp.cover.set_path(Some(path));
            return;
        }
        imp.cover.set_path(None);
        let CoverSource::Download(url) = source else {
            return;
        };

        // 本地文件丢了：后台重新下载，完成后把路径写回数据库再刷新这张卡片。
        // The local file is gone: download it again in the background, write
        // the path back to the database and refill this card.
        imp.cover_loading.set(true);
        let game_id = game.id;
        let covers = covers.clone();
        let this = send_weak(self);
        let request = url.clone();
        let downloader = covers.clone();
        downloader.fetch_async(&request, move |path| {
            // 回调跨线程，只有弱引用；回到界面线程后再升级。
            // The callback crossed threads with a weak reference only;
            // upgrade it now that we are back on the UI thread.
            let Some(this) = this.upgrade() else {
                return;
            };
            this.imp().cover_loading.set(false);
            // 下载失败：封面留空，下次刷新时再试。
            // Download failed: the cover stays empty and the next refresh
            // tries again.
            let Some(path) = path else {
                return;
            };
            match store_cover_path(game_id, &url, &path) {
                Some(updated) => {
                    let running = this.imp().running.get();
                    this.set_game(&updated, running, &covers);
                }
                // 游戏已被移除，或者地址换了：直接显示，不写数据库。
                // The game is gone or the URL changed: show it without
                // touching the database.
                None => this.imp().cover.set_path(Some(&path.to_string_lossy())),
            }
        });
    }
}

impl GameCard {
    /// 进入或退出多选模式：勾选框跟着显示或隐藏，信息按钮反过来。退出时取消勾选。
    ///
    /// Enters or leaves selection mode: the check box is shown or hidden,
    /// the info button the other way round. Leaving also unchecks the card.
    pub fn set_selecting(&self, selecting: bool) {
        let imp = self.imp();
        imp.selecting.set(selecting);
        imp.check.set_visible(selecting);
        imp.info_button.set_visible(!selecting);
        if !selecting {
            self.set_selected(false);
        }
    }

    /// 游戏库页是否处在多选模式。
    /// Whether the library page is in selection mode.
    pub fn selecting(&self) -> bool {
        self.imp().selecting.get()
    }

    /// 这张卡片是否被勾选。Whether the card is checked.
    pub fn is_selected(&self) -> bool {
        self.imp().selected.get()
    }

    /// 勾选或取消勾选。`selected` 为真就勾上，否则取消。
    ///
    /// Checks the card with `selected` set, unchecks it otherwise.
    pub fn set_selected(&self, selected: bool) {
        let imp = self.imp();
        if imp.selected.replace(selected) == selected {
            return;
        }
        imp.check.set_active(selected);
        if let Some(handler) = imp.toggled_handler.get() {
            handler(selected);
        }
    }

    /// 登记勾选变化时要调的函数，参数是新的勾选状态。
    ///
    /// Registers the function to call when the check changes, with its new
    /// state.
    pub(crate) fn connect_toggled(&self, handler: impl Fn(bool) + 'static) {
        self.imp().toggled_handler.set(std::rc::Rc::new(handler));
    }
}

/// 卡片名称下面那一行：有评分时是"★ 8.4 · 时长"，否则只有时长。
///
/// The line under the name of a card: "★ 8.4 · playtime" with a rating, and
/// only the playtime without one.
pub(crate) fn meta_text(game: &Game) -> String {
    let playtime = format_playtime(game.total_seconds);
    if game.rating > 0.0 {
        format!("★ {:.1} · {playtime}", game.rating)
    } else {
        playtime
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meta_line_has_the_rating_only_when_there_is_one() {
        let mut game = Game::default();
        assert_eq!(meta_text(&game), "0");
        game.total_seconds = 90 * 60;
        assert_eq!(meta_text(&game), format_playtime(90 * 60));
        // 有评分：星号、一位小数、时长。With a rating: star, one decimal, time.
        game.rating = 8.46;
        assert_eq!(
            meta_text(&game),
            format!("★ 8.5 · {}", format_playtime(90 * 60))
        );
    }
}
