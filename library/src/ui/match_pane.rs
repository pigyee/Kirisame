// SPDX-License-Identifier: AGPL-3.0-only
//! 搜索元数据并从结果里选一条的面板：一个搜索框、一行说明，下面是结果列表。添加游戏
//! 的对话框和详情页的"匹配元数据"都用它。
//!
//! 模板在 `ui/match_pane.ui`，结果的一行在代码里的 `result_row` 函数建：封面缩略图、标题、
//! 副标题和一个"选定"按钮，点按钮或者点整行都算选定。
//!
//! 搜索在后台线程里做。来源取自设置（VNDB 或 TouchGal），客户端在借数据库的一小会儿
//! 里建好，联网时不占着数据库。用户选定一条时调用面板登记的选择回调；写回数据库、关对话框
//! 这些事由使用面板的一方负责。
//!
//! A pane that searches metadata and lets the user pick one of the results: a
//! search entry, one line of explanation and the list of results below. The
//! Add Game dialog and "Match metadata" on the detail page both use it.
//!
//! The template is `ui/match_pane.ui`; one result row is created by the
//! private `result_row` function: a cover thumbnail, a title, a subtitle and
//! a "Select" button. Pressing the button or the row itself both select the
//! entry.
//!
//! The search runs on a background thread. The source comes from the
//! settings (VNDB or TouchGal); its client is built while the database is
//! borrowed for an instant and the database is not held during the network
//! calls. When the user picks an entry the selection callback registered by
//! the pane's owner is called; writing back to the database and closing the
//! dialog are up to whoever uses the pane.

use adw::prelude::*;
use glib::subclass::types::ObjectSubclassIsExt;
use gtk::glib;

use crate::cover::CoverCache;
use crate::i18n::tr;
use crate::meta::{self, MetaEntry, Searcher};
use crate::settings::{self, keys};
use crate::ui::common::{ancestor_window, send_weak};
use crate::ui::cover::Cover;

/// 一次最多取回多少条结果。How many results one search fetches at most.
const RESULT_LIMIT: usize = 12;
/// 结果旁边缩略图显示的尺寸。The size the thumbnail next to a result is
/// shown at.
const THUMB_WIDTH: i32 = 44;
const THUMB_HEIGHT: i32 = 66;
/// 缩略图裁剪时的放大倍数：裁得比显示的大，高分屏上不糊。
/// How much larger the thumbnail is cut than shown, so that it stays sharp
/// on high-density screens.
const THUMB_SCALE: i32 = 2;

/// 结果一行的副标题：有另外一种语言的标题时先放它，然后是发售日期和开发商，用
/// " · " 隔开；哪一项没有就跳过。
///
/// The subtitle of a result row: the title in the other language when there
/// is one, then the release date and the developer, separated by " · ";
/// whatever is missing is left out.
fn entry_subtitle(entry: &MetaEntry) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !entry.localized_title.is_empty() && entry.title != entry.localized_title {
        parts.push(&entry.title);
    }
    if !entry.released.is_empty() {
        parts.push(&entry.released);
    }
    if !entry.developer.is_empty() {
        parts.push(&entry.developer);
    }
    parts.join(" · ")
}

mod imp {
    use gtk::prelude::*;
    use std::cell::Cell;

    use adw::subclass::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild, glib};

    use crate::i18n::tr;
    use crate::meta::MetaEntry;
    use crate::ui::common::Handler;

    /// 搜索面板的实例数据。带 `#[template_child]` 的字段对应 `ui/match_pane.ui` 里的
    /// 同名 `id`。
    ///
    /// Instance data of the search pane. The `#[template_child]` fields match
    /// the ids of the same name in `ui/match_pane.ui`.
    #[derive(Default, CompositeTemplate)]
    #[template(file = "../../ui/match_pane.ui")]
    pub struct MatchPane {
        #[template_child]
        pub entry: TemplateChild<gtk::Entry>,
        #[template_child]
        pub search_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub search_content: TemplateChild<adw::ButtonContent>,
        #[template_child]
        pub hint: TemplateChild<gtk::Label>,
        #[template_child]
        pub content: TemplateChild<gtk::Stack>,
        #[template_child]
        pub status: TemplateChild<gtk::Label>,
        #[template_child]
        pub scroller: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub list: TemplateChild<gtk::ListBox>,
        /// 第几次搜索，每开始一次加一；晚到的旧结果靠它认出来并丢弃。
        ///
        /// Which search this is, increased every time one starts; an older
        /// result that arrives late is recognised by it and dropped.
        pub generation: Cell<u64>,

        /// 用户选定一条时要调的函数。
        /// The function to call when the user picks an entry.
        pub selected: Handler<dyn Fn(MetaEntry)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MatchPane {
        // 必须与 ui/match_pane.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/match_pane.ui.
        const NAME: &'static str = "Kr2MatchPane";
        type Type = super::MatchPane;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MatchPane {
        fn constructed(&self) {
            // 先让父类完成构造，模板里的子控件之后才可用。
            // Let the parent finish constructing first; the template children
            // only exist afterwards.
            self.parent_constructed();
            let obj = self.obj();

            // 需要翻译的文字在这里设置，模板文件本身不含译文。
            // Translated text is set here; the template holds none.
            self.search_content.set_label(&tr("add_search"));
            self.entry
                .set_placeholder_text(Some(&tr("search_placeholder")));

            // 点"搜索"或者在输入框里回车都开始搜索。
            // Pressing Search or pressing Enter in the entry both search.
            self.search_button.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    if let Some(obj) = obj {
                        obj.search();
                    }
                }
            ));
            self.entry.connect_activate(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    if let Some(obj) = obj {
                        obj.search();
                    }
                }
            ));
        }
    }

    impl WidgetImpl for MatchPane {}
    impl BoxImpl for MatchPane {}
}

glib::wrapper! {
    /// 搜索元数据并选定一条的面板。The metadata search-and-pick pane.
    pub struct MatchPane(ObjectSubclass<imp::MatchPane>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MatchPane {
    fn default() -> Self {
        Self::new()
    }
}

impl MatchPane {
    /// 创建一个还没搜索过的面板。
    /// Creates a pane that has not searched yet.
    pub fn new() -> Self {
        glib::Object::builder().build()
    }

    /// 搜索框上面那一行说明。The line of explanation above the results.
    pub fn set_hint(&self, text: &str) {
        self.imp().hint.set_label(text);
    }

    /// 搜索框里的文字（已去掉首尾空白）。
    /// The text in the search entry, without surrounding blanks.
    pub fn query(&self) -> String {
        self.imp().entry.text().trim().to_owned()
    }

    /// 填入搜索词，不搜索。Fills in the search term without searching.
    pub fn set_query(&self, text: &str) {
        self.imp().entry.set_text(text);
    }

    /// 登记用户选定一条时要调的函数。
    ///
    /// Registers the function to call when the user picks an entry.
    pub(crate) fn connect_selected(&self, handler: impl Fn(MetaEntry) + 'static) {
        self.imp().selected.set(std::rc::Rc::new(handler));
    }

    /// 按搜索框里的文字搜索，结果（或者"没有匹配结果"、出错的原因）显示在下面。
    ///
    /// Searches with the text in the entry and shows the results below, or
    /// "no matches", or the reason of a failure.
    pub(crate) fn search(&self) {
        let imp = self.imp();
        let query = self.query();
        if query.is_empty() {
            self.show_message(&tr("search_empty"), false);
            return;
        }
        imp.generation.set(imp.generation.get().wrapping_add(1));
        let generation = imp.generation.get();
        // 搜索期间按钮点不动，免得同一个词发好几次请求。
        // The button cannot be pressed while searching, so that one term
        // does not send several requests.
        imp.search_button.set_sensitive(false);
        self.show_message(&tr("searching"), false);

        // 客户端在借数据库的一小会儿里建好（token、标题语言都在里面），之后联网时
        // 不再占着数据库。
        //
        // The client is built while the database is borrowed (token and title
        // language are in there); the database is not held during the network
        // calls.
        let prepared = crate::db::with_shared(|db| {
            (
                Searcher::new(meta::current(db), db),
                settings::get_bool(db, keys::VNDB_NSFW_HIDE, false),
            )
        });
        let Some((searcher, hide_nsfw)) = prepared else {
            imp.search_button.set_sensitive(true);
            self.show_message(&tr("error"), true);
            return;
        };

        let this = send_weak(self);
        crate::http::run_async(
            move || searcher.search(&query, RESULT_LIMIT),
            move |result| {
                // 回调跨线程，只有弱引用；回到界面线程后再升级。
                // The callback crossed threads with a weak reference only;
                // upgrade it now that we are back on the UI thread.
                let Some(this) = this.upgrade() else {
                    return;
                };
                let imp = this.imp();
                // 这次搜索还在路上时又发起了新的一次：这次的结果作废。
                // A newer search started while this one was on its way, so
                // its result is dropped.
                if imp.generation.get() != generation {
                    return;
                }
                imp.search_button.set_sensitive(true);
                match result {
                    Ok(entries) if !entries.is_empty() => this.show_entries(entries, hide_nsfw),
                    Ok(_) => this.show_message(&tr("no_results"), false),
                    Err(error) => this.show_message(&error, true),
                }
            },
        );
    }

    /// 把 `entries` 显示成结果列表。`hide_nsfw` 打开时不给擦边、露骨的封面加载缩略图。
    /// 搜索结束时内部调用；也可以直接调它来显示一批现成的结果（集成测试就这样绕开
    /// 联网）。
    ///
    /// Shows `entries` as the list of results. With `hide_nsfw` on, no
    /// thumbnail is loaded for a suggestive or explicit cover. Called
    /// internally when a search ends; it can also be called directly to show
    /// a batch of results that is already there (the integration tests do so
    /// to stay off the network).
    pub fn show_entries(&self, entries: Vec<MetaEntry>, hide_nsfw: bool) {
        let imp = self.imp();
        imp.list.remove_all();
        // 封面缓存用来取缩略图；面板还不在主窗口的控件树里时就没有缩略图。
        // The cover cache fetches the thumbnails; while the pane is not in a
        // main window's widget tree there are none.
        let covers = ancestor_window(self).map(|window| window.covers());
        for entry in &entries {
            let this = send_weak(self);
            let pick = move |entry: MetaEntry| {
                if let Some(this) = this.upgrade() {
                    this.selected(entry);
                }
            };
            let row = result_row(entry, hide_nsfw, covers.as_ref(), pick.clone(), pick);
            imp.list.append(&row);
        }
        imp.content
            .set_visible_child(imp.scroller.upcast_ref::<gtk::Widget>());
    }

    /// 用户选定了 `entry`：交给登记的函数。
    ///
    /// The user picked `entry`: it is handed to the registered function.
    fn selected(&self, entry: MetaEntry) {
        if let Some(handler) = self.imp().selected.get() {
            handler(entry);
        }
    }

    /// 在列表的位置显示一行字。`error` 为真时按错误的样式（红色）显示。
    ///
    /// Shows one line of text in place of the list. With `error` set it uses
    /// the error style (red).
    fn show_message(&self, text: &str, error: bool) {
        let imp = self.imp();
        imp.status.set_label(text);
        imp.status
            .set_css_classes(if error { &["error"] } else { &["dim-label"] });
        imp.content
            .set_visible_child(imp.status.upcast_ref::<gtk::Widget>());
    }
}

/// 建出结果的一行：缩略图、标题、副标题和"选定"按钮。点按钮调 `on_button`，点整行调
/// `on_row`（两者通常是同一个函数）。
///
/// Builds one result row: the thumbnail, the title, the subtitle and the
/// "Select" button. Pressing the button calls `on_button`, pressing the row
/// itself calls `on_row` (usually the same function).
fn result_row(
    entry: &MetaEntry,
    hide_nsfw: bool,
    covers: Option<&CoverCache>,
    on_button: impl Fn(MetaEntry) + 'static,
    on_row: impl Fn(MetaEntry) + 'static,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(entry.display_title())
        .subtitle(entry_subtitle(entry))
        // 标题和副标题都只占一行，太长的末尾省略。
        // Title and subtitle take one line each; a long one is cut off with
        // an ellipsis.
        .title_lines(1)
        .subtitle_lines(1)
        // 名字里的下划线和尖括号是名字的一部分，不当 Pango 标记解释。
        // Underscores and angle brackets in a name are part of the name, not
        // Pango markup.
        .use_markup(false)
        .activatable(true)
        .build();

    // 封面缩略图：按设置不该显示的封面不放；面板不在主窗口里时没有缓存，也不放。
    //
    // The cover thumbnail: a cover that must not be shown by the settings is
    // left out, and so is every cover while the pane is in no main window
    // (there is no cache then).
    if entry.cover_allowed(hide_nsfw)
        && let Some(covers) = covers
    {
        let cover = Cover::new();
        cover.set_request_size(THUMB_WIDTH, THUMB_HEIGHT);
        cover.set_target_size(THUMB_WIDTH * THUMB_SCALE, THUMB_HEIGHT * THUMB_SCALE);
        cover.set_valign(gtk::Align::Center);
        row.add_prefix(&cover);
        let this = send_weak(&cover);
        let downloader = covers.clone();
        downloader.fetch_async(&entry.cover_url, move |path| {
            // 回调跨线程，只有弱引用；回到界面线程后再升级。
            // The callback crossed threads with a weak reference only;
            // upgrade it now that we are back on the UI thread.
            let Some(this) = this.upgrade() else {
                return;
            };
            // 没有文件说明下载失败：缩略图留空。
            // No file means the download failed: the thumbnail stays empty.
            let path = path.map(|path| path.to_string_lossy().into_owned());
            this.set_path(path.as_deref());
        });
    }

    // 选定时要交给使用方的条目，两个回调各拿一份。
    // The entry to hand over on selection; each callback gets its own copy.
    let entry = entry.clone();

    // "选定"按钮。The "Select" button.
    let button = gtk::Button::builder()
        .label(tr("select_result"))
        .valign(gtk::Align::Center)
        .build();
    button.connect_clicked(glib::clone!(
        #[strong]
        entry,
        move |_| on_button(entry.clone())
    ));
    row.add_suffix(&button);

    // 点整行也是选定。Pressing the row itself selects as well.
    row.connect_activate(glib::clone!(
        #[strong]
        entry,
        move |_| on_row(entry.clone())
    ));
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_subtitle_lists_what_is_there() {
        let mut entry = MetaEntry::default();
        assert_eq!(entry_subtitle(&entry), "");
        entry.released = "2004-04-28".to_owned();
        entry.developer = "Nitroplus".to_owned();
        // 只有日期和开发商。Only the date and the developer.
        assert_eq!(entry_subtitle(&entry), "2004-04-28 · Nitroplus");
        // 另一种语言的标题排在最前。The title in the other language comes
        // first.
        entry.title = "沙耶の唄".to_owned();
        entry.localized_title = "Saya no Uta".to_owned();
        assert_eq!(entry_subtitle(&entry), "沙耶の唄 · 2004-04-28 · Nitroplus");
        // 只有一种标题时不再重复一遍。With one title only it is not
        // repeated.
        entry.localized_title.clear();
        assert_eq!(entry_subtitle(&entry), "2004-04-28 · Nitroplus");
    }
}
