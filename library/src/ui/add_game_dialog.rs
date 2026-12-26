// SPDX-License-Identifier: AGPL-3.0-only
//! "添加游戏"对话框里的内容：选一个游戏目录或 XP3 文件，然后按它的名字搜索元数据。
//!
//! 对话框本身（标题、"取消"和"暂不匹配，直接添加"）是主窗口建的 `AdwAlertDialog`，这个
//! 控件放进它的 extra-child，见 [`crate::ui::window::AppWindow::show_add_game_dialog`]。
//! 模板在 `ui/add_game_dialog.ui`。
//!
//! - 两个按钮打开系统的文件选择框。选好之后路径显示在下面，并自动搜一次。
//! - 搜索和选定的部分在 `MatchPane` 里。用户选定一条，或者直接用对话框的按钮添加，
//!   之后的事（写数据库、刷新游戏库、关对话框）由主窗口做。
//!
//! The content of the Add Game dialog: pick a game folder or an XP3 file,
//! then search metadata by its name.
//!
//! The dialog itself (the title, Cancel and Add without matching) is an
//! `AdwAlertDialog` built by the main window, which puts this widget into its
//! extra-child, see
//! [`crate::ui::window::AppWindow::show_add_game_dialog`]. The template is
//! `ui/add_game_dialog.ui`.
//!
//! - The two buttons open the system's file chooser. Once something is picked
//!   its path is shown below and a search starts on its own.
//! - Searching and picking lives in the `MatchPane`. When the user picks an
//!   entry, or adds with the dialog's button instead, the main window does
//!   what follows (writing the database, refreshing the library, closing the
//!   dialog).

use std::path::{Path, PathBuf};

use glib::subclass::types::ObjectSubclassIsExt;
use gtk::{gio, glib, prelude::*};

use crate::i18n::tr;
use crate::meta::MetaEntry;
use crate::scanner::title_from_path;
use crate::ui::common::ancestor_window;

mod imp {
    use gtk::prelude::*;
    use std::cell::RefCell;
    use std::path::PathBuf;

    use adw::subclass::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild, glib};

    use crate::i18n::tr;
    use crate::ui::common::PickHandler;
    use crate::ui::match_pane::MatchPane;

    /// "添加游戏"内容的实例数据。带 `#[template_child]` 的字段对应 `ui/add_game_dialog.ui`
    /// 里的同名 `id`。
    ///
    /// Instance data of the Add Game content. The `#[template_child]` fields
    /// match the ids of the same name in `ui/add_game_dialog.ui`.
    #[derive(Default, CompositeTemplate)]
    #[template(file = "../../ui/add_game_dialog.ui")]
    pub struct AddGameDialog {
        #[template_child]
        pub pick_folder: TemplateChild<gtk::Button>,
        #[template_child]
        pub pick_folder_content: TemplateChild<adw::ButtonContent>,
        #[template_child]
        pub pick_xp3: TemplateChild<gtk::Button>,
        #[template_child]
        pub pick_xp3_content: TemplateChild<adw::ButtonContent>,
        #[template_child]
        pub picked: TemplateChild<gtk::Label>,
        #[template_child]
        pub match_pane: TemplateChild<MatchPane>,
        /// 选中的游戏目录或 XP3 文件。The chosen game folder or XP3 file.
        pub path: RefCell<Option<PathBuf>>,
        /// 选中的路径变了（或者被取消）时要调的函数。
        /// The function to call when the chosen path changes (or is cleared).
        pub picked_handler: PickHandler,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AddGameDialog {
        // 必须与 ui/add_game_dialog.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/add_game_dialog.ui.
        const NAME: &'static str = "Kr2AddGameDialog";
        type Type = super::AddGameDialog;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            MatchPane::static_type();
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for AddGameDialog {
        fn constructed(&self) {
            // 先让父类完成构造，模板里的子控件之后才可用。
            // Let the parent finish constructing first; the template children
            // only exist afterwards.
            self.parent_constructed();
            let obj = self.obj();

            // 需要翻译的文字在这里设置，模板文件本身不含译文。
            // Translated text is set here; the template holds none.
            self.pick_folder_content.set_label(&tr("add_pick_folder"));
            self.pick_xp3_content.set_label(&tr("add_pick_xp3"));
            self.match_pane.set_hint(&tr("add_search_hint"));

            // 两个按钮各打开一种文件选择框。
            // Each button opens one kind of file chooser.
            self.pick_folder.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    if let Some(obj) = obj {
                        obj.choose_folder();
                    }
                }
            ));
            self.pick_xp3.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    if let Some(obj) = obj {
                        obj.choose_xp3();
                    }
                }
            ));
        }
    }

    impl WidgetImpl for AddGameDialog {}
    impl BoxImpl for AddGameDialog {}
}

glib::wrapper! {
    /// "添加游戏"对话框里的内容。The content of the Add Game dialog.
    pub struct AddGameDialog(ObjectSubclass<imp::AddGameDialog>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for AddGameDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl AddGameDialog {
    /// 创建一个还没选中任何路径的内容控件。
    /// Creates the content with no path chosen yet.
    pub fn new() -> Self {
        let this: Self = glib::Object::builder().build();
        this.set_path(None);
        this
    }

    /// 选中的游戏目录或 XP3 文件。The chosen game folder or XP3 file.
    pub fn path(&self) -> Option<PathBuf> {
        self.imp().path.borrow().clone()
    }

    /// 选中 `path`（`None` 取消选择）：路径显示出来，搜索框换成从它猜出的标题，旧的结果
    /// 清掉。不搜索，见 [`AddGameDialog::search`]。
    ///
    /// Chooses `path` (`None` clears the choice): the path is shown, the
    /// search entry gets the title guessed from it and old results go. It
    /// does not search, see [`AddGameDialog::search`].
    pub fn set_path(&self, path: Option<&Path>) {
        let imp = self.imp();
        *imp.path.borrow_mut() = path.map(PathBuf::from);
        match path {
            Some(path) => {
                let text = path.to_string_lossy().into_owned();
                imp.picked.set_label(&text);
                // 名称被省略时鼠标停上去能看到完整路径。
                // The full path is available as a tooltip when it got cut.
                imp.picked.set_tooltip_text(Some(&text));
                imp.match_pane.set_query(&title_from_path(&text));
            }
            None => {
                imp.picked.set_label(&tr("add_none_selected"));
                imp.picked.set_tooltip_text(None::<&str>);
                imp.match_pane.set_query("");
            }
        }
        if let Some(handler) = imp.picked_handler.get() {
            handler(path);
        }
    }

    /// 按搜索框里的文字搜索。Searching with the text in the search entry.
    pub fn search(&self) {
        self.imp().match_pane.search();
    }

    /// 把 `entries` 直接显示成搜索结果（搜索结束时内部调用）。
    ///
    /// Shows `entries` as the search results (called internally when a
    /// search ends).
    pub fn show_entries(&self, entries: Vec<MetaEntry>, hide_nsfw: bool) {
        self.imp().match_pane.show_entries(entries, hide_nsfw);
    }

    /// 登记选中的路径变化时要调的函数。
    ///
    /// Registers the function to call when the chosen path changes.
    pub(crate) fn connect_picked(&self, handler: impl Fn(Option<&Path>) + 'static) {
        self.imp().picked_handler.set(std::rc::Rc::new(handler));
    }

    /// 登记用户在结果里选定一条时要调的函数。
    ///
    /// Registers the function to call when the user picks one of the results.
    pub(crate) fn connect_selected(&self, handler: impl Fn(MetaEntry) + 'static) {
        self.imp().match_pane.connect_selected(handler);
    }

    /// 打开文件选择框选一个目录。内容控件不在主窗口里时（比如测试里）什么都不做。
    ///
    /// Opens the file chooser for a folder. Nothing happens while the content
    /// is in no main window (in a test, say).
    fn choose_folder(&self) {
        let Some(parent) = ancestor_window(self) else {
            return;
        };
        let chooser = gtk::FileDialog::builder()
            .title(tr("add_pick_folder"))
            .build();
        let this = self.clone();
        glib::spawn_future_local(glib::clone!(
            #[weak_allow_none]
            this,
            async move {
                let chosen = chooser.select_folder_future(Some(&parent)).await;
                if let Some(this) = this {
                    this.chosen(chosen.ok().and_then(|file| file.path()));
                }
            }
        ));
    }

    /// 打开文件选择框选一个 XP3 文件；列表里只出现 `.xp3`。
    ///
    /// Opens the file chooser for an XP3 file; only `.xp3` files are listed.
    fn choose_xp3(&self) {
        let Some(parent) = ancestor_window(self) else {
            return;
        };
        let filter = gtk::FileFilter::new();
        // 匹配时分大小写，所以两种写法都要列上。
        // Patterns are case-sensitive, so both spellings are listed.
        filter.add_pattern("*.xp3");
        filter.add_pattern("*.XP3");
        filter.set_name(Some(&tr("add_pick_xp3")));
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .title(tr("add_pick_xp3"))
            .filters(&filters)
            .build();
        let this = self.clone();
        glib::spawn_future_local(glib::clone!(
            #[weak_allow_none]
            this,
            async move {
                let chosen = chooser.open_future(Some(&parent)).await;
                if let Some(this) = this {
                    this.chosen(chosen.ok().and_then(|file| file.path()));
                }
            }
        ));
    }

    /// 文件选择框关掉了：`chosen` 是选中的路径，取消时是 `None`。选了东西就自动搜一次。
    ///
    /// The file chooser closed: `chosen` is the picked path, `None` when it
    /// was cancelled. Something picked is searched for right away.
    fn chosen(&self, chosen: Option<PathBuf>) {
        match chosen {
            Some(path) => {
                self.set_path(Some(&path));
                self.search();
            }
            None => self.set_path(None),
        }
    }
}
