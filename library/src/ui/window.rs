// SPDX-License-Identifier: AGPL-3.0-only
//! 主窗口，对应 C++ 版的 `AppWindow`（`AppWindow.hpp` / `AppWindow.cpp`）。
//!
//! 窗口的控件在 `ui/window.ui` 里声明，这个文件只负责三件事：把模板和类型绑定起来、
//! 设置需要翻译的文字、把侧栏的选中项和页面切换连起来。提示条（toast）也从这里
//! 发出，整个窗口共用一个 toast 浮层。
//!
//! The main window, the counterpart of `AppWindow` (`AppWindow.hpp` /
//! `AppWindow.cpp`) in the C++ version.
//!
//! The widgets are declared in `ui/window.ui`. This file only binds the
//! template to the type, sets the translated strings, and connects the sidebar
//! selection to the page switch. Toasts are shown from here as well; the whole
//! window shares one toast overlay.

mod imp {
    use adw::subclass::prelude::*;
    use gtk::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild, glib};

    use crate::i18n::tr;

    /// 主窗口的实例数据。字段与 `ui/window.ui` 里同名的 `id` 一一对应，
    /// 少一个字段不会报错，多一个或写错名字会在创建窗口时 panic。
    ///
    /// Instance data of the main window. Each field matches the `id` of the
    /// same name in `ui/window.ui`; an id without a field is fine, a field
    /// without an id (or with a misspelled one) panics when the window is
    /// created.
    #[derive(Debug, Default, CompositeTemplate)]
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
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AppWindow {
        // 必须与 ui/window.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/window.ui.
        const NAME: &'static str = "Kr2AppWindow";
        type Type = super::AppWindow;
        type ParentType = adw::ApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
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

            // 侧栏选中哪一项，页面栈就显示同名的那一页（行上的 name 属性就是页面名）。
            // Selecting a sidebar entry shows the stack page of the same name
            // (the row's name property is the page name).
            self.nav_list.connect_row_selected(glib::clone!(
                #[weak]
                obj,
                move |_list, row| {
                    if let Some(row) = row {
                        obj.switch_page(&row.widget_name());
                    }
                }
            ));
            // 初始选中第一项（游戏库），页面栈默认显示的也是它。
            // The first entry (Library) is selected initially; it is also the
            // page the stack shows by default.
            if let Some(first) = self.nav_list.row_at_index(0) {
                self.nav_list.select_row(Some(&first));
            }
        }
    }

    impl WidgetImpl for AppWindow {}
    impl WindowImpl for AppWindow {}
    impl ApplicationWindowImpl for AppWindow {}
    impl AdwApplicationWindowImpl for AppWindow {}
}

use glib::subclass::types::ObjectSubclassIsExt;
use gtk::glib;
use gtk::prelude::*;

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

    /// 显示名称为 `name` 的主页面（`"library"`、`"stats"` 或 `"settings"`）。
    /// Shows the main page called `name` (`"library"`, `"stats"` or
    /// `"settings"`).
    pub fn switch_page(&self, name: &str) {
        // 复合模板里不能用 <packing> 给 GtkStack 的子控件命名（见 window.ui 的说明），
        // 所以这里按控件自己的 name 属性逐个找。
        //
        // <packing>, the usual way to name a GtkStack child, does not work
        // inside a composite template (see the note in window.ui), so the
        // children are searched by their own name property.
        let pages = &self.imp().pages;
        let mut child = pages.first_child();
        while let Some(widget) = child {
            if widget.widget_name() == name {
                pages.set_visible_child(&widget);
                return;
            }
            child = widget.next_sibling();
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
        toast.set_button_label(Some(&crate::i18n::tr("open_log")));
        toast.set_action_name(Some("app.open-sync-log"));
        self.imp().toasts.add_toast(toast);
    }
}
