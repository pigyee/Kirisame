// SPDX-License-Identifier: AGPL-3.0-only
//! 游戏库页面：顶上一排搜索、排序、筛选，下面是封面卡片网格；库里没有游戏或者搜索
//! 没有结果时换成一页说明文字。
//!
//! 模板在 `ui/library_page.ui`，网格里放的是 [`GameCard`]。双击卡片启动游戏，卡片上的
//! 信息按钮打开详情页。这两件事都要经过主窗口（它持有计时器和封面缓存），页面通过
//! [`ancestor_window`] 找到它，自己不存窗口的引用。
//!
//! 列数随可用宽度变化：每列至少 190 像素，最少两列，最多十二列。滚动区域一变宽
//! （水平滚动条的 page-size 跟着变）就重新算一次。
//!
//! 查询数据库在界面线程上直接做，很快；缺封面的卡片各自在后台下载，见 [`GameCard`]。
//! 搜索框停顿 250 毫秒才刷新网格，免得每敲一个字都重建一遍卡片。
//!
//! Library page: search, sorting and filtering on top, the cover grid below,
//! and a page of text instead when the library is empty or a search has no
//! results.
//!
//! The template is `ui/library_page.ui`; the grid holds [`GameCard`]s. A
//! double click starts the game, the info button on a card opens the detail
//! page. Both go through the main window (which owns the playtime tracker and
//! the cover cache); the page finds it with [`ancestor_window`] and keeps no
//! reference to it itself.
//!
//! The number of columns follows the width available: each column is at least
//! 190 pixels, from two up to twelve columns. It is recomputed whenever the
//! scrolled area changes width (the page size of the horizontal adjustment
//! changes with it).
//!
//! The database query runs on the UI thread directly; it is fast. Cards whose
//! cover is missing download it in the background, see [`GameCard`]. The
//! grid is refreshed only after a 250 ms pause in typing, so that each
//! keystroke does not rebuild every card.

use std::collections::HashSet;
use std::time::Duration;

use glib::subclass::types::ObjectSubclassIsExt;
use gtk::{glib, prelude::*};

use crate::cover::CoverCache;
use crate::i18n::tr;
use crate::model::{Game, SortKey};
use crate::ui::common::ancestor_window;
use crate::ui::game_card::GameCard;

/// 每一列至少这么宽（像素）。Each column is at least this wide, in pixels.
const MIN_COLUMN_WIDTH: i32 = 190;
/// 列数的上下限。Lower and upper bound of the column count.
const MIN_COLUMNS: i32 = 2;
const MAX_COLUMNS: i32 = 12;

/// 搜索框停顿多久才刷新网格。How long the search entry must be idle before
/// the grid refreshes.
const SEARCH_DELAY: Duration = Duration::from_millis(250);

/// 排序下拉框的选项，顺序与 [`SortKey::ALL`] 相同。
/// Options of the sort drop-down, in the order of [`SortKey::ALL`].
const SORT_OPTIONS: [&str; 5] = [
    "sort_recent",
    "sort_added",
    "sort_name",
    "sort_rating",
    "sort_time",
];

/// 筛选下拉框的选项：先是"全部"，然后是四种游玩状态。
/// Options of the filter drop-down: "All" first, then the four statuses.
const FILTER_OPTIONS: [&str; 5] = ["filter_all", "status_0", "status_1", "status_2", "status_3"];

/// 可用宽度 `width` 能放下几列卡片：每列至少 [`MIN_COLUMN_WIDTH`]，再夹在上下限之间。
///
/// How many columns of cards fit in `width`: at least
/// [`MIN_COLUMN_WIDTH`] each, clamped to the bounds.
fn column_count(width: i32) -> i32 {
    (width.max(0) / MIN_COLUMN_WIDTH).clamp(MIN_COLUMNS, MAX_COLUMNS)
}

/// 排序下拉框第 `index` 项对应的排序方式；越界时按第一项。
///
/// The sort order of option `index` of the drop-down; out of range gives
/// the first one.
fn sort_key_at(index: u32) -> SortKey {
    SortKey::ALL
        .get(index as usize)
        .copied()
        .unwrap_or(SortKey::Recent)
}

/// 筛选下拉框第 `index` 项对应的状态：第 0 项是"全部"（`None`），其余依次是状态 0 到 3。
///
/// The status selected by option `index` of the filter: option 0 is "all"
/// (`None`), the others are statuses 0 to 3 in order.
fn status_filter_at(index: u32) -> Option<i32> {
    (index > 0).then_some(index as i32 - 1)
}

mod imp {
    use gtk::prelude::*;
    use std::cell::{Cell, RefCell};

    use adw::subclass::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild, glib};

    use super::{FILTER_OPTIONS, SORT_OPTIONS};
    use crate::i18n::tr;
    use crate::ui::common::{ancestor_window, string_list};
    use crate::ui::game_card::GameCard;

    /// 游戏库页面的实例数据。带 `#[template_child]` 的字段对应 `ui/library_page.ui`
    /// 里的同名 `id`。
    ///
    /// Instance data of the library page. The `#[template_child]` fields match
    /// the ids of the same name in `ui/library_page.ui`.
    #[derive(Default, CompositeTemplate)]
    #[template(file = "../../ui/library_page.ui")]
    pub struct LibraryPage {
        #[template_child]
        pub title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub search: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub sort: TemplateChild<gtk::DropDown>,
        #[template_child]
        pub filter: TemplateChild<gtk::DropDown>,
        #[template_child]
        pub content: TemplateChild<gtk::Stack>,
        #[template_child]
        pub empty_page: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub scroller: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub flow: TemplateChild<gtk::FlowBox>,
        /// 上一次算出的列数；没算过时为 0。
        /// The column count computed last; 0 before the first time.
        pub columns: Cell<i32>,
        /// 等搜索框停顿用的定时器。The timer waiting for the typing to pause.
        pub search_timer: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LibraryPage {
        // 必须与 ui/library_page.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/library_page.ui.
        const NAME: &'static str = "Kr2LibraryPage";
        type Type = super::LibraryPage;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            GameCard::static_type();
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for LibraryPage {
        fn constructed(&self) {
            // 先让父类完成构造，模板里的子控件之后才可用。
            // Let the parent finish constructing first; the template children
            // only exist afterwards.
            self.parent_constructed();
            let obj = self.obj();

            // 需要翻译的文字都在这里设置，模板文件本身不含译文。
            // Every translated string is set here; the template holds none.
            self.title.set_title(&tr("nav_library"));
            self.search
                .set_placeholder_text(Some(&tr("search_placeholder")));
            self.sort.set_model(Some(&string_list(&SORT_OPTIONS)));
            self.filter.set_model(Some(&string_list(&FILTER_OPTIONS)));

            // 搜索框每变一次就重新计时，停顿够了才刷新。
            // Every change restarts the timer; the grid refreshes once the
            // typing has paused.
            self.search.connect_changed(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    if let Some(obj) = obj {
                        obj.schedule_refresh();
                    }
                }
            ));
            // 排序、筛选变了立即刷新。Sorting and filtering refresh at once.
            self.sort.connect_selected_notify(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    if let Some(obj) = obj {
                        obj.refresh();
                    }
                }
            ));
            self.filter.connect_selected_notify(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    if let Some(obj) = obj {
                        obj.refresh();
                    }
                }
            ));

            // 双击（或回车激活）一张卡片启动游戏。
            // A double click (or activating a card with the keyboard) starts
            // the game.
            self.flow.connect_child_activated(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_, child| {
                    let Some(obj) = obj else {
                        return;
                    };
                    let Some(card) = child.downcast_ref::<GameCard>() else {
                        return;
                    };
                    let (Some(window), Some(game)) = (ancestor_window(&obj), card.game()) else {
                        return;
                    };
                    window.launch_game(&game);
                }
            ));

            // 滚动区域的宽度体现在水平滚动条的 page-size 上，它一变就重排列数。
            // The width of the scrolled area shows in the page size of the
            // horizontal adjustment; each change recomputes the columns.
            let adjustment = self.scroller.hadjustment();
            adjustment.connect_changed(glib::clone!(
                #[weak_allow_none]
                obj,
                move |adjustment| {
                    if let Some(obj) = obj {
                        obj.refit_columns(adjustment.page_size() as i32);
                    }
                }
            ));
        }
    }

    impl WidgetImpl for LibraryPage {}
    impl BoxImpl for LibraryPage {}
}

glib::wrapper! {
    /// 游戏库页面。The library page.
    pub struct LibraryPage(ObjectSubclass<imp::LibraryPage>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl LibraryPage {
    /// 按可用宽度 `width`（像素）设置列数；宽度没变到需要增减一列时什么也不做。
    ///
    /// Sets the column count for `width` pixels of width; does nothing while
    /// the width does not change the count.
    pub(crate) fn refit_columns(&self, width: i32) {
        let columns = column_count(width);
        let imp = self.imp();
        if imp.columns.get() == columns {
            return;
        }
        imp.columns.set(columns);
        // 最少和最多设成同一个数，网格就固定每行这么多列，每列平分宽度。
        // With the minimum and the maximum set to the same number, the grid
        // always has that many columns and splits the width evenly.
        imp.flow.set_min_children_per_line(columns as u32);
        imp.flow.set_max_children_per_line(columns as u32);
    }

    /// 等搜索框停顿之后刷新网格；上一次排定的刷新被取消。
    ///
    /// Refreshes the grid after a pause; a refresh scheduled earlier is
    /// cancelled.
    pub(crate) fn schedule_refresh(&self) {
        let imp = self.imp();
        if let Some(previous) = imp.search_timer.borrow_mut().take() {
            previous.remove();
        }
        let this = self.clone();
        let source = glib::timeout_add_local_once(
            SEARCH_DELAY,
            glib::clone!(
                #[weak_allow_none]
                this,
                move || {
                    if let Some(this) = this {
                        // 定时器到点：清掉记录，免得下次去删一个已经不存在的源。
                        // The timer fired: forget it, so the next change does not
                        // try to remove a source that is gone.
                        this.imp().search_timer.borrow_mut().take();
                        this.refresh();
                    }
                }
            ),
        );
        *imp.search_timer.borrow_mut() = Some(source);
    }

    /// 按搜索框、排序和筛选的当前取值重建网格。
    ///
    /// Rebuilds the grid from the current search text, sort order and filter.
    pub(crate) fn refresh(&self) {
        let imp = self.imp();
        let query = imp.search.text().to_string();
        let sort = sort_key_at(imp.sort.selected());
        let status = status_filter_at(imp.filter.selected());
        let games: Vec<Game> = crate::db::with_shared(|db| db.list_games(&query, status, sort))
            .and_then(Result::ok)
            .unwrap_or_default();

        // 运行中的游戏在卡片上带一个圆点；封面缓存用来补下丢失的封面。两者都在
        // 主窗口里，页面还不在窗口的控件树里时按"没有"处理。
        //
        // Running games get a dot on their card, and the cover cache refetches
        // lost covers. Both live in the main window; while the page is not in
        // a window's widget tree yet, "none" is assumed.
        let window = ancestor_window(self);
        let running: HashSet<i64> = window
            .as_ref()
            .map(|window| window.running_ids().into_iter().collect())
            .unwrap_or_default();
        let covers = window.map_or_else(CoverCache::new, |window| window.covers().clone());

        while let Some(child) = imp.flow.first_child() {
            imp.flow.remove(&child);
        }
        for game in &games {
            let card = GameCard::new(game, running.contains(&game.id), &covers);
            imp.flow.append(&card);
        }

        // 没有卡片可显示时换成说明页。空库和"搜不到"用不同的文字。
        // Without cards the status page is shown instead, with different text
        // for an empty library and for a search without results.
        if games.is_empty() {
            let library_empty =
                crate::db::with_shared(|db| db.list_games("", None, SortKey::Added))
                    .and_then(Result::ok)
                    .is_none_or(|all| all.is_empty());
            imp.empty_page.set_title(&tr(if library_empty {
                "empty_title"
            } else {
                "no_results"
            }));
            imp.empty_page
                .set_description(library_empty.then(|| tr("empty_body")).as_deref());
        }
        imp.content.set_visible_child(if games.is_empty() {
            imp.empty_page.upcast_ref::<gtk::Widget>()
        } else {
            imp.scroller.upcast_ref::<gtk::Widget>()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_follow_the_width_within_the_bounds() {
        // 很窄时也至少两列；宽到一定程度封顶十二列。
        // Very narrow still gets two columns; wide enough caps at twelve.
        assert_eq!(column_count(-5), MIN_COLUMNS);
        assert_eq!(column_count(0), MIN_COLUMNS);
        assert_eq!(column_count(189), MIN_COLUMNS);
        assert_eq!(column_count(380), MIN_COLUMNS);
        assert_eq!(column_count(570), 3);
        assert_eq!(column_count(886), 4);
        assert_eq!(column_count(190 * 12), 12);
        assert_eq!(column_count(190 * 12 + 500), MAX_COLUMNS);
    }

    #[test]
    fn drop_down_options_map_to_sort_orders_and_statuses() {
        // 排序选项的顺序必须与 SortKey::ALL 相同。
        // The sort options must follow the order of SortKey::ALL.
        for (index, key) in SortKey::ALL.iter().enumerate() {
            assert_eq!(sort_key_at(index as u32), *key);
        }
        assert_eq!(sort_key_at(99), SortKey::Recent);
        // 筛选：0 是全部，之后依次是状态 0 到 3。
        // Filter: 0 is all, then statuses 0 to 3.
        assert_eq!(status_filter_at(0), None);
        assert_eq!(status_filter_at(1), Some(0));
        assert_eq!(status_filter_at(4), Some(3));
    }
}
