// SPDX-License-Identifier: AGPL-3.0-only
//! 界面代码。控件用 GtkBuilder 模板描述，在 Rust 里绑定行为。
//!
//! 布局与 C++ 版一致，但不再用代码一行行拼控件：每个控件有一个 `.ui` 模板放在
//! `library/ui/`，文件名与 `src/ui/` 里对应的模块相同。
//!
//! 模块一览（建议按这个顺序读）：
//!
//! | 模块 | 职责 | 模板 |
//! | --- | --- | --- |
//! | `common` | 各页面共用的小工具：格式化、确认对话框、封面加载、找到主窗口 | 无 |
//! | `cover` | 封面控件（图片 + 加载转圈） | `cover.ui` |
//! | `game_card` | 游戏库里的一张卡片（多选时带勾选框） | `game_card.ui` |
//! | `library_page` | 游戏库页：搜索、排序、筛选、卡片网格、多选模式 | `library_page.ui` |
//! | `detail_page` | 游戏详情页（推到导航栈上） | `detail_page.ui` |
//! | `match_pane` | 搜索元数据并选定一条的面板 | `match_pane.ui` |
//! | `add_game_dialog` | "添加游戏"对话框的内容 | `add_game_dialog.ui` |
//! | `batch_import_dialog` | "批量导入"对话框的内容 | `batch_import_dialog.ui` |
//! | `stats_page` | 统计页：数字、饼图、游玩记录 | `stats_page.ui` |
//! | `settings_page` | 设置页 | `settings_page.ui` |
//! | `window` | 主窗口：把页面装在一起，持有计时器和封面缓存 | `window.ui` |
//!
//! 维护约定：
//! - 模板里的 `id` 与 Rust 结构体里同名的 `#[template_child]` 字段对应。改了模板就
//!   要同步改字段。
//! - 模板里不写需要翻译的文字。译文在控件的 `constructed()` 里用 [`crate::i18n::tr`]
//!   设置，所以模板里的 `label` 只是占位。
//! - 自定义控件（类名以 `Kr2` 开头）在自己的模板里用 `<template class="Kr2…">` 声明，
//!   在别的模板里用 `<object class="Kr2…">` 引用；引用方要在自己的 `class_init` 里先
//!   调用对方的 `static_type()`，对方的模板才会先绑定好。
//! - 页面不保存主窗口的引用，用 `common::ancestor_window` 顺着控件树去找；窗口通过
//!   公开方法（启动游戏、同步存档等）提供动作，提示条也由它发出。
//! - 控件只能在界面线程上使用。后台任务的结果经 [`crate::http::run_async`] 回来时，
//!   回调里只能带 `common::send_weak` 给出的弱引用，升级之后再碰控件。
//!
//! UI code. Widgets are described by GtkBuilder templates and their behaviour
//! is bound from Rust.
//!
//! The layout matches the C++ version, but widgets are no longer assembled
//! line by line in code: each widget has a `.ui` template in `library/ui/`,
//! named after the module under `src/ui/` it belongs to.
//!
//! The modules (suggested reading order):
//!
//! | Module | Responsibility | Template |
//! | --- | --- | --- |
//! | `common` | Helpers shared by the pages: formatting, the confirmation dialog, cover loading, finding the main window | none |
//! | `cover` | The cover widget (image + loading spinner) | `cover.ui` |
//! | `game_card` | One card of the library grid (with a check box in selection mode) | `game_card.ui` |
//! | `library_page` | Library page: search, sorting, filtering, the card grid, selection mode | `library_page.ui` |
//! | `detail_page` | Game detail page (pushed onto the navigation stack) | `detail_page.ui` |
//! | `match_pane` | The metadata search-and-pick pane | `match_pane.ui` |
//! | `add_game_dialog` | Content of the Add Game dialog | `add_game_dialog.ui` |
//! | `batch_import_dialog` | Content of the Import in Bulk dialog | `batch_import_dialog.ui` |
//! | `stats_page` | Stats page: figures, pie chart, sessions | `stats_page.ui` |
//! | `settings_page` | Settings page | `settings_page.ui` |
//! | `window` | Main window: holds the pages, the playtime tracker and the cover cache | `window.ui` |
//!
//! Conventions for maintainers:
//! - An `id` in a template matches the `#[template_child]` field of the same
//!   name in the Rust struct. Changing a template means changing the field.
//! - Templates contain no translatable strings. Translations are set in the
//!   widget's `constructed()` with [`crate::i18n::tr`], so a `label` in a
//!   template is only a placeholder.
//! - Custom widgets (class names starting with `Kr2`) are declared in their
//!   own template as `<template class="Kr2…">` and used from other templates
//!   as `<object class="Kr2…">`; the user calls the other type's
//!   `static_type()` in its own `class_init` first, so that the other
//!   template is bound in time.
//! - Pages keep no reference to the main window; they look for it up the
//!   widget tree with `common::ancestor_window`. The window offers its
//!   actions (launching a game, syncing saves, ...) as public methods and
//!   shows the toasts.
//! - Widgets may only be used on the UI thread. When a background task
//!   reports back through [`crate::http::run_async`], its callback may only
//!   carry the weak reference handed out by `common::send_weak`; upgrade it
//!   before touching any widget.

/// 对话框的内容控件是公开的：集成测试要从窗口弹出的 `AdwAlertDialog` 上取回它们
/// （`extra_child`），往里填内容。
///
/// The content widgets of the dialogs are public: integration tests get
/// them back from the `AdwAlertDialog` the window shows (`extra_child`) to
/// fill them in.
pub mod add_game_dialog;
pub mod batch_import_dialog;
pub(crate) mod common;
pub(crate) mod cover;
pub(crate) mod detail_page;
/// 游戏卡片是多选模式下被勾选的东西，所以是公开的，集成测试要能勾它。
///
/// Cards are what gets checked in selection mode, hence public: the
/// integration tests need to check them.
pub mod game_card;
pub(crate) mod library_page;
/// 搜索面板是"匹配元数据"对话框的全部内容，所以也是公开的：集成测试要从那个对话框上
/// 取回它，往里填结果。
///
/// The search pane is the whole content of the Match metadata dialog, hence
/// public too: integration tests get it back from that dialog to fill in
/// results.
pub mod match_pane;
pub(crate) mod settings_page;
pub(crate) mod stats_page;
pub mod window;

#[cfg(test)]
mod tests {
    //! 模板文件的静态检查，不需要显示，CI 里也跑。
    //!
    //! Static checks of the template files; they need no display and run in
    //! CI as well.

    use std::path::{Path, PathBuf};

    /// `library/` 目录。The `library/` directory.
    fn manifest_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
    }

    /// 读出一个文本文件，失败时带上路径。
    ///
    /// Reads a text file, naming it on failure.
    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
    }

    /// 解析一个模板文件，要求它是合法的 XML。
    ///
    /// Parses a template file, requiring well-formed XML.
    fn parse<'text>(path: &Path, text: &'text str) -> roxmltree::Document<'text> {
        roxmltree::Document::parse(text)
            .unwrap_or_else(|err| panic!("{} is not well-formed XML: {err}", path.display()))
    }

    /// 模板里所有带 `id` 的控件名。Every widget id in a template.
    fn template_ids(module: &str) -> Vec<String> {
        let path = manifest_dir().join("ui").join(format!("{module}.ui"));
        let text = read(&path);
        parse(&path, &text)
            .descendants()
            .filter(|node| node.is_element())
            .filter_map(|node| node.attribute("id"))
            .map(str::to_owned)
            .collect()
    }

    /// 源码里所有带 `#[template_child]` 的字段名。
    ///
    /// Every field name marked `#[template_child]` in the source.
    fn template_children(module: &str) -> Vec<String> {
        let path = manifest_dir()
            .join("src")
            .join("ui")
            .join(format!("{module}.rs"));
        let text = read(&path);
        let mut names = Vec::new();
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            if line.trim() != "#[template_child]" {
                continue;
            }
            // 属性和字段之间可能还夹着一行文档注释。
            // A doc comment may sit between the attribute and the field.
            let field = std::iter::from_fn(|| lines.next())
                .find(|line| !line.trim_start().starts_with("///") && !line.trim().is_empty())
                .unwrap_or_default()
                .trim()
                .to_owned();
            let name = field
                .trim_start_matches("pub")
                .trim_start_matches("(crate)")
                .split(':')
                .next()
                .unwrap_or_default()
                .trim();
            names.push(name.to_owned());
        }
        names
    }

    #[test]
    fn templates_are_well_formed_xml() {
        let ui_dir = manifest_dir().join("ui");
        let mut templates: Vec<PathBuf> = std::fs::read_dir(&ui_dir)
            .unwrap_or_else(|err| panic!("list {}: {err}", ui_dir.display()))
            .map(|entry| entry.expect("a directory entry").path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "ui"))
            .collect();
        templates.sort();
        assert!(templates.len() >= 10, "{templates:?}");
        for path in templates {
            let text = read(&path);
            let document = parse(&path, &text);
            // <layout> 的写法在新旧 GTK 4 里不一样（4.24 要写在 <object> 里面，之前的版本
            // 要写在 <child> 里），模板里一律不用，定位交给 GtkBox 和 GtkSizeGroup。
            //
            // <layout> is written differently in old and new GTK 4 (4.24 wants
            // it inside <object>, earlier versions inside <child>), so the
            // templates never use it and leave positioning to GtkBox and
            // GtkSizeGroup.
            assert!(
                !document
                    .descendants()
                    .any(|node| node.has_tag_name("layout")),
                "{} uses <layout>, whose syntax differs between GTK 4 versions",
                path.display()
            );
        }
    }

    #[test]
    fn template_children_match_the_template_ids() {
        // 每个有模板的模块都要检查；字段名写错在这里失败，而不是等到创建窗口时 panic。
        // Every module with a template is checked; a misspelled field fails
        // here instead of panicking when the window is created.
        for module in [
            "add_game_dialog",
            "batch_import_dialog",
            "cover",
            "detail_page",
            "game_card",
            "library_page",
            "match_pane",
            "settings_page",
            "stats_page",
            "window",
        ] {
            let ids = template_ids(module);
            let fields = template_children(module);
            assert!(
                !fields.is_empty(),
                "{module}.rs declares no template children"
            );
            for field in &fields {
                assert!(
                    ids.contains(field),
                    "{module}.ui has no id \"{field}\"; every #[template_child] field needs an id of the same name"
                );
            }
        }
    }
}
