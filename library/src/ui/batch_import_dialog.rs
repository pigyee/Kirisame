// SPDX-License-Identifier: AGPL-3.0-only
//! "批量导入"对话框里的内容：选一个目录，列出里面找到的、还没在游戏库里的游戏，每行
//! 一个勾选框（默认都勾上）。
//!
//! 对话框本身（标题、"取消"和"导入所选"）是主窗口建的 `AdwAlertDialog`，这个控件放进它
//! 的 extra-child，见 [`crate::ui::window::AppWindow::show_batch_import_dialog`]。模板在
//! `ui/batch_import_dialog.ui`。
//!
//! 找游戏用的是 [`scanner::scan`]（最多往下两层），在后台线程里做；已经在库里的路径
//! 不在列表里。勾选变化时通知使用方，导入本身由主窗口做。
//!
//! The content of the Import in Bulk dialog: pick a folder, list the games
//! found in it that are not in the library yet, one check box per line (all
//! checked by default).
//!
//! The dialog itself (the title, Cancel and Import selected) is an
//! `AdwAlertDialog` built by the main window, which puts this widget into its
//! extra-child, see
//! [`crate::ui::window::AppWindow::show_batch_import_dialog`]. The template
//! is `ui/batch_import_dialog.ui`.
//!
//! Games are found with [`scanner::scan`] (two levels deep at most) on a
//! background thread; paths already in the library are left out of the list.
//! Whoever uses the widget is told when the check marks change; the import
//! itself is done by the main window.

use std::path::{Path, PathBuf};

use adw::prelude::*;
use glib::subclass::types::ObjectSubclassIsExt;
use gtk::glib;

use crate::i18n::{tr, trf};
use crate::scanner;
use crate::ui::common::{ancestor_window, send_weak};

/// 这个路径是否已经在游戏库里。Whether the path is already in the library.
fn in_library(db: &crate::db::Database, path: &Path) -> bool {
    db.game_by_path(&path.to_string_lossy())
        .ok()
        .flatten()
        .is_some()
}

mod imp {
    use gtk::prelude::*;
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;

    use adw::subclass::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild, glib};

    use crate::i18n::tr;
    use crate::ui::common::Handler;

    /// "批量导入"内容的实例数据。带 `#[template_child]` 的字段对应
    /// `ui/batch_import_dialog.ui` 里的同名 `id`。
    ///
    /// Instance data of the Import in Bulk content. The `#[template_child]`
    /// fields match the ids of the same name in `ui/batch_import_dialog.ui`.
    #[derive(Default, CompositeTemplate)]
    #[template(file = "../../ui/batch_import_dialog.ui")]
    pub struct BatchImportDialog {
        #[template_child]
        pub pick_folder: TemplateChild<gtk::Button>,
        #[template_child]
        pub pick_folder_content: TemplateChild<adw::ButtonContent>,
        #[template_child]
        pub status: TemplateChild<gtk::Label>,
        #[template_child]
        pub scroller: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub list: TemplateChild<gtk::ListBox>,
        /// 列表里的候选，每项带着它的勾选框。
        /// The candidates in the list, each with its check box.
        pub candidates: RefCell<Vec<(PathBuf, gtk::CheckButton)>>,
        /// 第几次扫描，每开始一次加一；晚到的旧结果靠它认出来并丢弃。
        ///
        /// Which scan this is, increased every time one starts; an older
        /// result that arrives late is recognised by it and dropped.
        pub generation: Cell<u64>,
        /// 最近发起的那次扫描还没回来。
        /// The scan started last has not come back yet.
        pub scanning: Cell<bool>,
        /// 勾选变了时要调的函数。
        /// The function to call when the check marks change.
        pub selection_handler: Handler<dyn Fn()>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BatchImportDialog {
        // 必须与 ui/batch_import_dialog.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/batch_import_dialog.ui.
        const NAME: &'static str = "Kr2BatchImportDialog";
        type Type = super::BatchImportDialog;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for BatchImportDialog {
        fn constructed(&self) {
            // 先让父类完成构造，模板里的子控件之后才可用。
            // Let the parent finish constructing first; the template children
            // only exist afterwards.
            self.parent_constructed();
            let obj = self.obj();

            // 需要翻译的文字在这里设置，模板文件本身不含译文。
            // Translated text is set here; the template holds none.
            self.pick_folder_content.set_label(&tr("batch_pick_folder"));

            self.pick_folder.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    if let Some(obj) = obj {
                        obj.choose_folder();
                    }
                }
            ));
        }
    }

    impl WidgetImpl for BatchImportDialog {}
    impl BoxImpl for BatchImportDialog {}
}

glib::wrapper! {
    /// "批量导入"对话框里的内容。The content of the Import in Bulk dialog.
    pub struct BatchImportDialog(ObjectSubclass<imp::BatchImportDialog>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for BatchImportDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl BatchImportDialog {
    /// 创建一个还没扫描过的内容控件。
    /// Creates the content with nothing scanned yet.
    pub fn new() -> Self {
        glib::Object::builder().build()
    }

    /// 在后台扫描 `root`，把找到的、还没在游戏库里的游戏列出来，全部默认勾上。
    /// 集成测试直接调它，绕开文件选择框。
    ///
    /// Scans `root` in the background and lists the games found that are not
    /// in the library yet, all checked by default. The integration tests call
    /// it directly, skipping the file chooser.
    pub fn scan(&self, root: &Path) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get().wrapping_add(1));
        let generation = imp.generation.get();
        imp.scanning.set(true);
        imp.status.set_label(&tr("scanning"));
        imp.scroller.set_visible(false);
        imp.list.remove_all();
        imp.candidates.borrow_mut().clear();

        let root = root.to_path_buf();
        let this = send_weak(self);
        crate::http::run_async(
            move || {
                // 读目录可能慢（比如在网络盘上），所以放到了后台；数据库只在过滤的
                // 这一小会儿里用。
                //
                // Reading the directory may be slow (on a network drive, say),
                // hence the background; the database is only used for the
                // short moment of filtering.
                let found = scanner::scan(&root);
                crate::db::with_shared(|db| {
                    found
                        .into_iter()
                        .filter(|path| !in_library(db, path))
                        .collect::<Vec<PathBuf>>()
                })
                .unwrap_or_default()
            },
            move |paths| {
                // 回调跨线程，只有弱引用；回到界面线程后再升级。
                // The callback crossed threads with a weak reference only;
                // upgrade it now that we are back on the UI thread.
                let Some(this) = this.upgrade() else {
                    return;
                };
                // 这次扫描还在路上时又发起了新的一次：这次的结果作废。
                // A newer scan started while this one was on its way, so its
                // result is dropped.
                if this.imp().generation.get() != generation {
                    return;
                }
                this.imp().scanning.set(false);
                this.show_candidates(paths);
            },
        );
    }

    /// 把 `paths` 显示成候选列表，全部默认勾上。扫描结束时内部调用；也可以直接调它来
    /// 显示一批现成的结果。
    ///
    /// Shows `paths` as the candidates, all checked by default. Called
    /// internally when a scan ends; it can also be called directly to show a
    /// batch of results that is already there.
    pub fn show_candidates(&self, paths: Vec<PathBuf>) {
        let imp = self.imp();
        imp.list.remove_all();
        let count = paths.len();
        {
            let mut candidates = imp.candidates.borrow_mut();
            candidates.clear();
            for path in paths {
                let text = path.to_string_lossy().into_owned();
                let mut title = scanner::title_from_path(&text);
                if title.is_empty() {
                    title = text.clone();
                }
                let check = gtk::CheckButton::builder()
                    .valign(gtk::Align::Center)
                    .active(true)
                    .build();
                let row = candidate_row(&title, &text, &check);
                // 勾选框和点整行是同一回事。点整行时勾选框自己不动，要在这里改它；
                // 一改它下面的 toggled 就会发出去。
                //
                // The check box and pressing the row do the same thing.
                // Pressing the row does not move the box itself, so it is
                // changed here; that makes the box emit toggled below.
                let weak_check = check.downgrade();
                row.connect_activate(move |_| {
                    if let Some(check) = weak_check.upgrade() {
                        check.set_active(!check.is_active());
                    }
                });
                let this = self.downgrade();
                check.connect_toggled(move |_| {
                    if let Some(this) = this.upgrade() {
                        this.selection_changed();
                    }
                });
                candidates.push((path, check));
                imp.list.append(&row);
            }
        }
        // 一个都没找到时说明里写明；找到了就显示列表和个数。
        // Without a single find the line says so; otherwise the list and the
        // count are shown.
        imp.scroller.set_visible(count > 0);
        imp.status.set_label(&if count == 0 {
            tr("batch_none_found")
        } else {
            trf("batch_found", &[&count])
        });
        self.selection_changed();
    }

    /// 最近发起的那次扫描（见 [`scan`](Self::scan)）回来没有。集成测试靠它等扫描结束。
    ///
    /// Whether the scan started last (see [`scan`](Self::scan)) has come
    /// back. The integration tests wait for a scan with it.
    pub fn is_scanning(&self) -> bool {
        self.imp().scanning.get()
    }

    /// 勾选中的候选，按列表顺序。The checked candidates, in list order.
    pub fn selected(&self) -> Vec<PathBuf> {
        self.imp()
            .candidates
            .borrow()
            .iter()
            .filter(|(_, check)| check.is_active())
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// 登记勾选变化时要调的函数。
    ///
    /// Registers the function to call when the check marks change.
    pub(crate) fn connect_selection_changed(&self, handler: impl Fn() + 'static) {
        self.imp().selection_handler.set(std::rc::Rc::new(handler));
    }

    /// 勾选变了：交给登记的函数。
    ///
    /// The check marks changed: it is handed to the registered function.
    fn selection_changed(&self) {
        if let Some(handler) = self.imp().selection_handler.get() {
            handler();
        }
    }

    /// 打开文件选择框选一个目录，选中后扫描它。内容控件不在主窗口里时（比如测试里）
    /// 什么都不做。
    ///
    /// Opens the file chooser for a folder and scans the one that gets
    /// picked. Nothing happens while the content is in no main window (in a
    /// test, say).
    fn choose_folder(&self) {
        let Some(parent) = ancestor_window(self) else {
            return;
        };
        let chooser = gtk::FileDialog::builder()
            .title(tr("batch_pick_folder"))
            .build();
        let this = self.clone();
        glib::spawn_future_local(glib::clone!(
            #[weak_allow_none]
            this,
            async move {
                let chosen = chooser.select_folder_future(Some(&parent)).await;
                if let Some(this) = this
                    && let Some(path) = chosen.ok().and_then(|file| file.path())
                {
                    this.scan(&path);
                }
            }
        ));
    }
}

/// 建出候选的一行：标题（从路径猜的）、路径和一个勾选框。点整行等于点勾选框。
///
/// Builds one candidate row: a title (guessed from the path), the path and a
/// check box. Pressing the row is the same as pressing the box.
fn candidate_row(title: &str, path: &str, check: &gtk::CheckButton) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(path)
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
    // 路径被省略时鼠标停上去能看到全文。
    // The full path is available as a tooltip when it got cut.
    row.set_tooltip_text(Some(path));
    row.add_suffix(check);
    row
}
