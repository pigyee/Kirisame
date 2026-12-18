// SPDX-License-Identifier: AGPL-3.0-only
//! 设置页：外观、元数据来源（VNDB / TouchGal）、WebDAV 云存档、游戏默认参数、存储。
//!
//! 模板在 `ui/settings_page.ui`，五组 `AdwPreferencesGroup`。每一行改了就立刻存进数据库
//! （`settings` 表），没有"保存"按钮；把数据库里的值填回控件的期间（`filling` 为真）
//! 控件的信号不再写回数据库。
//!
//! 换元数据来源或标题语言之后会问一句要不要按新设置重新拉一遍所有游戏的数据；测试
//! WebDAV 连接、清除封面缓存也是这里发起，但都在主窗口里做
//! （`AppWindow::refresh_all_metadata` 等），页面只管发出请求。
//!
//! 需要翻译的文字（各行的标题、下拉框的选项）都在 `constructed()` 里设置。
//!
//! Settings page: appearance, metadata source (VNDB / TouchGal), WebDAV cloud
//! saves, game defaults, storage.
//!
//! The template is `ui/settings_page.ui`, five `AdwPreferencesGroup`s. Every
//! row is stored in the database (the `settings` table) the moment it
//! changes; there is no "save" button. While the values from the database
//! are filled back into the widgets (`filling` is set), their signals are not
//! written back.
//!
//! After the metadata source or the title language changes, the user is
//! asked whether to re-fetch the data of every game with the new setting.
//! Testing the WebDAV connection and clearing the cover cache also start
//! here, but happen in the main window
//! (`AppWindow::refresh_all_metadata` and others); the page only issues
//! the requests.
//!
//! Every translated string (row titles, drop-down options) is set in
//! `constructed()`.

use adw::prelude::*;
use glib::subclass::types::ObjectSubclassIsExt;
use gtk::glib;

use crate::db::Database;
use crate::http::run_async;
use crate::i18n::tr;
use crate::settings::{self, keys};
use crate::ui::common::{ancestor_window, confirm, format_size, send_weak, string_list};

/// 主题下拉框的选项和存进设置里的值，顺序一一对应。
/// Options of the theme drop-down and the values stored in the settings, in
/// the same order.
const THEME_OPTIONS: [&str; 3] = ["theme_system", "theme_light", "theme_dark"];
const THEME_VALUES: [&str; 3] = ["system", "light", "dark"];

/// 元数据来源下拉框的选项和值。Options and values of the source drop-down.
const SOURCE_OPTIONS: [&str; 2] = ["meta_source_vndb", "meta_source_touchgal"];
const SOURCE_VALUES: [&str; 2] = ["vndb", "touchgal"];

/// 标题语言下拉框存进设置里的值：`auto` 跟随系统，空串是原文标题，其余是语言代码。
///
/// Values of the title-language drop-down as stored in the settings: `auto`
/// follows the system, an empty string means the original title, the rest
/// are language codes.
const LANGUAGE_VALUES: [&str; 6] = ["auto", "", "zh-Hans", "zh-Hant", "ja", "en"];
/// 语言自己的名字，不翻译。The names of the languages, not translated.
const LANGUAGE_NAMES: [&str; 4] = ["简体中文", "繁體中文", "日本語", "English"];

/// 设置值 `setting` 对应下拉框的第几项；不是其中任何一项时按第一项。
///
/// Index of the drop-down option for the setting `setting`; the first one
/// when it is none of them.
fn combo_index(values: &[&str], setting: &str) -> u32 {
    values
        .iter()
        .position(|value| *value == setting)
        .unwrap_or(0) as u32
}

/// 下拉框第 `index` 项存进设置里的值；越界时按第一项。
///
/// Value to store for option `index` of a drop-down; the first one when out
/// of range.
fn combo_value<'a>(values: &[&'a str], index: u32) -> &'a str {
    values.get(index as usize).copied().unwrap_or(values[0])
}

/// 标题语言下拉框的选项：两条译文，然后是四种语言各自用自己的文字写。
///
/// Options of the title-language drop-down: two translations, then the four
/// languages written in their own words.
fn language_options() -> gtk::StringList {
    let texts: Vec<String> = [tr("vndb_lang_auto"), tr("vndb_lang_orig")]
        .into_iter()
        .chain(LANGUAGE_NAMES.iter().map(|name| (*name).to_owned()))
        .collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    gtk::StringList::new(&texts)
}

/// 写一个文字设置；出错时打到 stderr，不打断界面。
///
/// Stores one text setting; an error goes to stderr and does not disturb
/// the UI.
fn save(key: &str, value: &str) {
    if let Some(Err(err)) = crate::db::with_shared(|db| settings::set(db, key, value)) {
        eprintln!("Kirisame-Library: write setting {key}: {err}");
    }
}

/// 写一个开关设置；出错时打到 stderr。
///
/// Stores one boolean setting; an error goes to stderr.
fn save_bool(key: &str, value: bool) {
    if let Some(Err(err)) = crate::db::with_shared(|db| settings::set_bool(db, key, value)) {
        eprintln!("Kirisame-Library: write setting {key}: {err}");
    }
}

/// 设置页各行的当前取值，一次从数据库里读出来。
///
/// The current value of every row of the page, read from the database in
/// one go.
struct Values {
    /// 主题：`system` / `light` / `dark`。
    theme: String,
    /// 元数据来源：`vndb` / `touchgal`。
    source: String,
    /// VNDB 的 API token。The VNDB API token.
    token: String,
    /// 标题语言，取值见 [`LANGUAGE_VALUES`]。
    language: String,
    /// 是否隐藏敏感封面。Whether sensitive covers are hidden.
    hide_nsfw: bool,
    /// WebDAV 服务器地址。The WebDAV server address.
    webdav_url: String,
    /// WebDAV 用户名。The WebDAV user name.
    webdav_user: String,
    /// WebDAV 密码。The WebDAV password.
    webdav_pass: String,
    /// 远端目录。The remote folder.
    webdav_base: String,
    /// 游戏退出后自动上传存档。Upload saves after a game exits.
    auto_upload: bool,
    /// 默认窗口尺寸，写成 `"1280x720"`。Default window size as `"1280x720"`.
    window_size: String,
    /// 默认全屏启动。Launch fullscreen by default.
    fullscreen: bool,
}

impl Values {
    /// 从数据库读出全部设置。Reads every setting from the database.
    fn read(db: &Database) -> Self {
        let (width, height) = settings::default_window_size(db);
        Self {
            theme: settings::get(db, keys::THEME, "system"),
            source: settings::get(db, keys::META_SOURCE, "vndb"),
            token: settings::get(db, keys::VNDB_TOKEN, ""),
            language: settings::get(db, keys::VNDB_LANG, "auto"),
            hide_nsfw: settings::get_bool(db, keys::VNDB_NSFW_HIDE, false),
            webdav_url: settings::get(db, keys::WEBDAV_URL, ""),
            webdav_user: settings::get(db, keys::WEBDAV_USER, ""),
            webdav_pass: settings::get(db, keys::WEBDAV_PASS, ""),
            webdav_base: settings::get(db, keys::WEBDAV_BASE, settings::DEFAULT_WEBDAV_BASE),
            auto_upload: settings::get_bool(db, keys::AUTO_UPLOAD_ON_EXIT, true),
            window_size: format!("{width}x{height}"),
            fullscreen: settings::get_bool(db, keys::DEFAULT_FULLSCREEN, false),
        }
    }
}

mod imp {
    use std::cell::Cell;

    use adw::subclass::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild, glib};

    use super::*;
    use crate::http::run_async;

    /// 设置页的实例数据。带 `#[template_child]` 的字段对应 `ui/settings_page.ui` 里的
    /// 同名 `id`。
    ///
    /// Instance data of the settings page. The `#[template_child]` fields match
    /// the ids of the same name in `ui/settings_page.ui`.
    #[derive(Default, CompositeTemplate)]
    #[template(file = "../../ui/settings_page.ui")]
    pub struct SettingsPage {
        #[template_child]
        pub toolbar: TemplateChild<adw::ToolbarView>,
        #[template_child]
        pub title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub appearance_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub theme_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub vndb_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub source_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub token_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub lang_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub nsfw_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub webdav_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub url_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub url_tip: TemplateChild<gtk::Label>,
        #[template_child]
        pub user_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub pass_row: TemplateChild<adw::PasswordEntryRow>,
        #[template_child]
        pub base_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub test_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub auto_upload_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub game_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub size_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub fullscreen_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub storage_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub cache_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub cache_size_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub clear_button: TemplateChild<gtk::Button>,
        /// 正在把数据库里的值填回控件：这时它们的信号不该再写回数据库。
        /// Values from the database are being filled in; their signals must
        /// not reach the database now.
        pub filling: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SettingsPage {
        // 必须与 ui/settings_page.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/settings_page.ui.
        const NAME: &'static str = "Kr2SettingsPage";
        type Type = super::SettingsPage;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for SettingsPage {
        fn constructed(&self) {
            // 先让父类完成构造，模板里的子控件之后才可用。
            // Let the parent finish constructing first; the template children
            // only exist afterwards.
            self.parent_constructed();
            let obj = self.obj();

            // 需要翻译的文字都在这里设置，模板文件本身不含译文。
            // Every translated string is set here; the template holds none.
            self.title.set_title(&tr("nav_settings"));
            self.appearance_group.set_title(&tr("settings_appearance"));
            self.theme_row.set_title(&tr("theme"));
            self.theme_row.set_model(Some(&string_list(&THEME_OPTIONS)));
            self.vndb_group.set_title(&tr("settings_vndb"));
            self.source_row.set_title(&tr("meta_source"));
            self.source_row
                .set_model(Some(&string_list(&SOURCE_OPTIONS)));
            self.token_row.set_title(&tr("vndb_token"));
            self.lang_row.set_title(&tr("vndb_lang"));
            self.lang_row.set_model(Some(&language_options()));
            self.nsfw_row.set_title(&tr("vndb_nsfw"));
            self.webdav_group.set_title(&tr("settings_webdav"));
            self.url_row.set_title(&tr("webdav_url"));
            self.url_tip.set_label(&tr("webdav_url_tip"));
            self.user_row.set_title(&tr("webdav_user"));
            self.pass_row.set_title(&tr("webdav_pass"));
            self.base_row.set_title(&tr("webdav_base"));
            self.test_button.set_label(&tr("webdav_test"));
            self.auto_upload_row.set_title(&tr("auto_upload_exit"));
            self.game_group.set_title(&tr("settings_game"));
            self.size_row.set_title(&tr("default_size"));
            self.fullscreen_row.set_title(&tr("fullscreen"));
            self.storage_group.set_title(&tr("storage"));
            self.cache_row.set_title(&tr("cover_cache"));
            self.clear_button.set_label(&tr("clear_cover_cache"));

            // 主题：存下来并马上套用。
            // Theme: stored and applied right away.
            self.theme_row.connect_selected_notify(glib::clone!(
                #[weak_allow_none]
                obj,
                move |row| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if obj.imp().filling.get() {
                        return;
                    }
                    let theme = combo_value(&THEME_VALUES, row.selected());
                    if let Some(db) = crate::db::lock_shared() {
                        let _ = settings::set(&db, keys::THEME, theme);
                        settings::apply_theme(&db);
                    }
                }
            ));

            // 元数据来源：存下来，再问要不要按新来源重拉所有游戏的数据。
            // Metadata source: stored, then ask whether to re-fetch the data
            // of every game from the new source.
            self.source_row.connect_selected_notify(glib::clone!(
                #[weak_allow_none]
                obj,
                move |row| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if obj.imp().filling.get() {
                        return;
                    }
                    save(
                        keys::META_SOURCE,
                        combo_value(&SOURCE_VALUES, row.selected()),
                    );
                    if ancestor_window(&obj).is_some() {
                        confirm(
                            obj.upcast_ref(),
                            &tr("meta_refresh_title"),
                            &tr("meta_refresh_body"),
                            &tr("refresh"),
                            glib::clone!(
                                #[weak_allow_none]
                                obj,
                                move || {
                                    let Some(obj) = obj else {
                                        return;
                                    };
                                    if let Some(window) = ancestor_window(&obj) {
                                        window.refresh_all_metadata();
                                    }
                                }
                            ),
                        );
                    }
                }
            ));

            // API token。The API token.
            self.token_row.connect_changed(glib::clone!(
                #[weak_allow_none]
                obj,
                move |row| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if obj.imp().filling.get() {
                        return;
                    }
                    save(keys::VNDB_TOKEN, &row.text());
                }
            ));

            // 标题语言：存下来，再问要不要刷新已匹配游戏的 VNDB 数据。
            // Title language: stored, then ask whether to refresh the VNDB
            // data of the matched games.
            self.lang_row.connect_selected_notify(glib::clone!(
                #[weak_allow_none]
                obj,
                move |row| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if obj.imp().filling.get() {
                        return;
                    }
                    save(
                        keys::VNDB_LANG,
                        combo_value(&LANGUAGE_VALUES, row.selected()),
                    );
                    if ancestor_window(&obj).is_some() {
                        confirm(
                            obj.upcast_ref(),
                            &tr("vndb_refresh_title"),
                            &tr("vndb_refresh_body"),
                            &tr("refresh"),
                            glib::clone!(
                                #[weak_allow_none]
                                obj,
                                move || {
                                    let Some(obj) = obj else {
                                        return;
                                    };
                                    if let Some(window) = ancestor_window(&obj) {
                                        window.refresh_vndb_entries();
                                    }
                                }
                            ),
                        );
                    }
                }
            ));

            // 隐藏敏感封面。Hide sensitive covers.
            self.nsfw_row.connect_active_notify(glib::clone!(
                #[weak_allow_none]
                obj,
                move |row| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if !obj.imp().filling.get() {
                        save_bool(keys::VNDB_NSFW_HIDE, row.is_active());
                    }
                }
            ));

            // WebDAV 的四项：改了就存。
            // The four WebDAV fields: stored as soon as they change.
            for (row, key) in [
                (&self.url_row, keys::WEBDAV_URL),
                (&self.user_row, keys::WEBDAV_USER),
                (&self.base_row, keys::WEBDAV_BASE),
            ] {
                row.connect_changed(glib::clone!(
                    #[weak_allow_none]
                    obj,
                    move |row| {
                        let Some(obj) = obj else {
                            return;
                        };
                        if obj.imp().filling.get() {
                            return;
                        }
                        save(key, &row.text());
                    }
                ));
            }
            self.pass_row.connect_changed(glib::clone!(
                #[weak_allow_none]
                obj,
                move |row| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if obj.imp().filling.get() {
                        return;
                    }
                    save(keys::WEBDAV_PASS, &row.text());
                }
            ));

            // 测试连接：在主窗口里做。
            // Test connection: done by the main window.
            self.test_button.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    if let Some(window) = obj.as_ref().and_then(ancestor_window) {
                        window.test_webdav();
                    }
                }
            ));

            // 游戏退出后自动上传存档。
            // Upload saves after a game exits.
            self.auto_upload_row.connect_active_notify(glib::clone!(
                #[weak_allow_none]
                obj,
                move |row| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if !obj.imp().filling.get() {
                        save_bool(keys::AUTO_UPLOAD_ON_EXIT, row.is_active());
                    }
                }
            ));

            // 默认窗口尺寸：写得不对时标红，不存。
            // Default window size: marked red and not stored when invalid.
            self.size_row.connect_changed(glib::clone!(
                #[weak_allow_none]
                obj,
                move |row| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if obj.imp().filling.get() {
                        return;
                    }
                    if settings::parse_window_size(&row.text()).is_some() {
                        obj.imp().size_row.remove_css_class("error");
                        save(keys::DEFAULT_SIZE, &row.text());
                    } else {
                        obj.imp().size_row.add_css_class("error");
                    }
                }
            ));
            // 按回车还不对就提示一声。
            // Still invalid when Enter is pressed: say so.
            self.size_row.connect_apply(glib::clone!(
                #[weak_allow_none]
                obj,
                move |row| {
                    if settings::parse_window_size(&row.text()).is_none()
                        && let Some(window) = obj.as_ref().and_then(ancestor_window)
                    {
                        window.toast(&tr("error"));
                    }
                }
            ));

            // 默认全屏启动。Fullscreen by default.
            self.fullscreen_row.connect_active_notify(glib::clone!(
                #[weak_allow_none]
                obj,
                move |row| {
                    let Some(obj) = obj else {
                        return;
                    };
                    if !obj.imp().filling.get() {
                        save_bool(keys::DEFAULT_FULLSCREEN, row.is_active());
                    }
                }
            ));

            // 清除封面缓存：删文件在后台线程做，完成后清掉数据库里记的路径并刷新网格。
            // Clear the cover cache: files are deleted on a background thread;
            // the paths recorded in the database are cleared afterwards and
            // the grid refreshes.
            self.clear_button.connect_clicked(glib::clone!(
                #[weak_allow_none]
                obj,
                move |_| {
                    let Some(obj) = obj else {
                        return;
                    };
                    let Some(window) = ancestor_window(&obj) else {
                        return;
                    };
                    let covers = window.covers();
                    let this = send_weak(&obj);
                    run_async(
                        move || covers.clear(),
                        move |removed| {
                            let Some(this) = this.upgrade() else {
                                return;
                            };
                            let Some(window) = ancestor_window(&this) else {
                                return;
                            };
                            if let Err(err) = removed {
                                eprintln!("Kirisame-Library: clear the cover cache: {err}");
                            }
                            // 路径一并清掉，网格才会按需重新下载。
                            // With the paths gone the grid downloads covers
                            // again on demand.
                            let _ = crate::db::with_shared(|db| db.reset_cover_paths());
                            window.refresh_library();
                            window.toast(&tr("cache_cleared"));
                            this.load_cache_size();
                        },
                    );
                }
            ));
        }
    }

    impl WidgetImpl for SettingsPage {}
    impl BoxImpl for SettingsPage {}
}

glib::wrapper! {
    /// 设置页。The settings page.
    pub struct SettingsPage(ObjectSubclass<imp::SettingsPage>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl SettingsPage {
    /// 把数据库里的设置填回各行。每次切到这一页时调用。
    ///
    /// Fills the rows from the settings in the database. Called each time
    /// this page is shown.
    pub(crate) fn load(&self) {
        let imp = self.imp();
        let Some(values) = crate::db::lock_shared().map(|db| Values::read(&db)) else {
            return;
        };
        imp.filling.set(true);
        imp.theme_row
            .set_selected(combo_index(&THEME_VALUES, &values.theme));
        imp.source_row
            .set_selected(combo_index(&SOURCE_VALUES, &values.source));
        imp.token_row.set_text(&values.token);
        imp.lang_row
            .set_selected(combo_index(&LANGUAGE_VALUES, &values.language));
        imp.nsfw_row.set_active(values.hide_nsfw);
        imp.url_row.set_text(&values.webdav_url);
        imp.user_row.set_text(&values.webdav_user);
        imp.pass_row.set_text(&values.webdav_pass);
        imp.base_row.set_text(&values.webdav_base);
        imp.auto_upload_row.set_active(values.auto_upload);
        imp.size_row.set_text(&values.window_size);
        imp.size_row.remove_css_class("error");
        imp.fullscreen_row.set_active(values.fullscreen);
        imp.filling.set(false);
        self.load_cache_size();
    }

    /// 在后台算出封面缓存占了多少空间，显示在"封面缓存"一行上。
    ///
    /// Works out on a background thread how much space the cover cache takes
    /// and shows it on the "Cover cache" row.
    fn load_cache_size(&self) {
        let imp = self.imp();
        imp.cache_size_label.set_label("…");
        let covers = ancestor_window(self).map_or_else(Default::default, |window| window.covers());
        let this = send_weak(self);
        run_async(
            move || covers.size_bytes(),
            move |bytes| {
                let Some(this) = this.upgrade() else {
                    return;
                };
                this.imp().cache_size_label.set_label(&format_size(bytes));
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_down_values_and_indexes_match() {
        // 每个值都能找回自己的序号，再从序号找回原值。
        // Every value finds its index, and the index gives the value back.
        for values in [&THEME_VALUES[..], &SOURCE_VALUES[..], &LANGUAGE_VALUES[..]] {
            for (index, value) in values.iter().enumerate() {
                assert_eq!(combo_index(values, value), index as u32, "{value:?}");
                assert_eq!(combo_value(values, index as u32), *value);
            }
            // 认不出的值和越界的序号都按第一项。
            // An unknown value and an index out of range both give the first
            // option.
            assert_eq!(combo_index(values, "nonsense"), 0);
            assert_eq!(combo_value(values, u32::MAX), values[0]);
        }
        // 空串（原文标题）也是合法的一项。
        // The empty string (original title) is a valid option too.
        assert_eq!(combo_index(&LANGUAGE_VALUES, ""), 1);
    }

    #[test]
    fn values_are_read_with_the_documented_defaults() {
        let db = Database::open_in_memory().expect("an in-memory database");
        let values = Values::read(&db);
        assert_eq!(
            (values.theme.as_str(), values.source.as_str()),
            ("system", "vndb")
        );
        assert_eq!(
            (values.language.as_str(), values.hide_nsfw),
            ("auto", false)
        );
        assert_eq!(
            values.window_size,
            format!(
                "{}x{}",
                settings::DEFAULT_WINDOW_SIZE.0,
                settings::DEFAULT_WINDOW_SIZE.1
            )
        );
        assert!(values.auto_upload);
        assert!(!values.fullscreen);
        assert_eq!(values.webdav_base, settings::DEFAULT_WEBDAV_BASE);
    }
}
