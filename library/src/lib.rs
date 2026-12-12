// SPDX-License-Identifier: AGPL-3.0-only
//! Kirisame 游戏库前端（Rust 实现）的库部分；可执行文件的入口在 `main.rs`。
//!
//! 模块划分与 C++ 版（`library/cpp/`）的文件大体一一对应，方便两边对照：
//!
//! | 模块 | 职责 | C++ 对应 |
//! | --- | --- | --- |
//! | [`model`] | 数据结构：游戏、游玩记录、排序方式 | `Database.hpp` 里的结构体 |
//! | [`db`] | SQLite 数据库 | `Database.cpp` |
//! | [`settings`] | 设置项的键名与读写 | `Settings.cpp` |
//! | [`i18n`] | 中英文界面文字 | `I18n.cpp` |
//! | [`paths`] | 数据目录和文件的位置 | `main.cpp` / `CoverCache.cpp` / `SyncService.cpp` 里散落的路径 |
//! | [`launcher`] | 查找、启动引擎 | `GameLauncher.cpp` |
//! | [`ui`] | 界面（GtkBuilder 模板 + Rust） | `AppWindow.cpp`、各页面、各对话框 |
//! | [`app`] | 应用对象与启动流程 | `main.cpp` |
//!
//! 读代码的建议：先看 [`model`] 和 [`db`] 了解数据长什么样，再看 [`ui`]；网络和同步
//! 相关的模块（后续里程碑加入）都建立在 [`db`] 之上。
//!
//! Library part of the Rust implementation of the Kirisame game library front
//! end; the executable's entry point is in `main.rs`.
//!
//! The modules correspond roughly one to one to the files of the C++ version
//! (`library/cpp/`), which makes the two easy to compare:
//!
//! | Module | Responsibility | C++ counterpart |
//! | --- | --- | --- |
//! | [`model`] | Data structures: games, sessions, sort order | the structs in `Database.hpp` |
//! | [`db`] | SQLite database | `Database.cpp` |
//! | [`settings`] | Setting keys and accessors | `Settings.cpp` |
//! | [`i18n`] | English and Chinese UI strings | `I18n.cpp` |
//! | [`paths`] | Locations of the data directory and files | paths scattered over `main.cpp` / `CoverCache.cpp` / `SyncService.cpp` |
//! | [`launcher`] | Finding and launching the engines | `GameLauncher.cpp` |
//! | [`ui`] | The UI (GtkBuilder templates + Rust) | `AppWindow.cpp`, the pages and dialogs |
//! | [`app`] | Application object and start-up | `main.cpp` |
//!
//! Suggested reading order: [`model`] and [`db`] first to see what the data
//! looks like, then [`ui`]; the networking and sync modules (added in later
//! milestones) all build on [`db`].

pub mod app;
pub mod db;
pub mod i18n;
pub mod launcher;
pub mod model;
pub mod paths;
pub mod settings;
pub mod ui;
