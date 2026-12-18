// SPDX-License-Identifier: AGPL-3.0-only
//! 游戏卡片：封面、名称、一行"评分 · 时长"，以及打开详情页的信息按钮；游戏运行中时
//! 名称前面亮一个小绿点。卡片是游戏库网格（GtkFlowBox）的一个子项。
//!
//! 模板在 `ui/game_card.ui`。卡片只负责显示一个 [`Game`]：双击启动游戏的逻辑在游戏库
//! 页面（它收到 GtkFlowBox 的 `child-activated` 信号），信息按钮则直接请主窗口打开
//! 详情页。
//!
//! 封面先看本地缓存文件；文件丢了但数据库里记得下载地址，就在后台重新下载一次，
//! 下载完把新的路径写回数据库（[`store_cover_path`]）。下载期间如果网格刷新、同一
//! 张卡片重新填入同一个游戏，这次下载不被打断。
//!
//! Game card: the cover, the name, a line "rating · playtime" and an info
//! button that opens the detail page; while the game is running a small green
//! dot lights up in front of the name. The card is one child of the library
//! grid (GtkFlowBox).
//!
//! The template is `ui/game_card.ui`. A card only displays one [`Game`]:
//! starting a game by double click lives in the library page (which receives
//! the `child-activated` signal of the GtkFlowBox), and the info button asks
//! the main window to open the detail page.
//!
//! The cover comes from the cached file first; if the file is gone but the
//! download URL is still in the database, it is downloaded again in the
//! background and the new path is written back ([`store_cover_path`]). If the
//! grid refreshes while the download runs and the same card is filled with
//! the same game again, the download is not interrupted.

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
    use crate::ui::common::ancestor_window;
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
        pub cover: TemplateChild<Cover>,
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
    pub(crate) fn new(game: &Game, running: bool, covers: &CoverCache) -> Self {
        let card: Self = glib::Object::builder().build();
        card.set_game(game, running, covers);
        card
    }

    /// 卡片上显示的游戏。The game on the card.
    pub(crate) fn game(&self) -> Option<Game> {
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
        let source = cover_source(game);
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
