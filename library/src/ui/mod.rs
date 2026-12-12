// SPDX-License-Identifier: AGPL-3.0-only
//! 界面代码。控件用 GtkBuilder 模板描述，在 Rust 里绑定行为。
//!
//! 布局与 C++ 版一致，但不再用代码一行行拼控件：每个控件有一个 `.ui` 模板放在
//! `library/ui/`，文件名与 `src/ui/` 里对应的模块相同。
//!
//! 维护约定：
//! - 模板里的 `id` 与 Rust 结构体里同名的 `#[template_child]` 字段对应。改了模板就
//!   要同步改字段。
//! - 模板里不写需要翻译的文字。译文在控件的 `constructed()` 里用 [`crate::i18n::tr`]
//!   设置，所以模板里的 `label` 只是占位。
//! - 自定义控件（类名以 `Kr2` 开头）在自己的模板里用 `<template class="Kr2…">` 声明，
//!   在别的模板里用 `<object class="Kr2…">` 引用。
//!
//! UI code. Widgets are described by GtkBuilder templates and their behaviour
//! is bound from Rust.
//!
//! The layout matches the C++ version, but widgets are no longer assembled
//! line by line in code: each widget has a `.ui` template in `library/ui/`,
//! named after the module under `src/ui/` it belongs to.
//!
//! Conventions for maintainers:
//! - An `id` in a template matches the `#[template_child]` field of the same
//!   name in the Rust struct. Changing a template means changing the field.
//! - Templates contain no translatable strings. Translations are set in the
//!   widget's `constructed()` with [`crate::i18n::tr`], so a `label` in a
//!   template is only a placeholder.
//! - Custom widgets (class names starting with `Kr2`) are declared in their
//!   own template as `<template class="Kr2…">` and used from other templates
//!   as `<object class="Kr2…">`.

pub mod window;
