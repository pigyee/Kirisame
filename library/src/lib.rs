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
//! | [`http`] | HTTP 客户端，外加把工作挪到后台线程的小工具 | `Http.cpp` |
//! | [`vndb`] | VNDB 的元数据 | `VndbClient.cpp` |
//! | [`touchgal`] | TouchGal 的元数据 | `TouchGalClient.cpp` |
//! | [`meta`] | 元数据的统一入口：共用的条目结构、按设置选来源 | `MetaSource.cpp`、`VndbEntry` |
//! | [`cover`] | 封面缓存 | `CoverCache.cpp` |
//! | [`webdav`] | WebDAV 客户端 | `WebDavClient.cpp` |
//! | [`sync`] | 存档打包与云端同步 | `SyncService.cpp` |
//! | [`launcher`] | 查找、启动引擎 | `GameLauncher.cpp` |
//! | [`scanner`] | 添加游戏时在磁盘上找游戏、猜标题 | `AddGameDialog.cpp`、`BatchImportDialog.cpp` 里的那部分 |
//! | [`playtime`] | 游玩时长记录 | `PlaytimeTracker.cpp` |
//! | [`ui`] | 界面（GtkBuilder 模板 + Rust） | `AppWindow.cpp`、各页面、各对话框 |
//! | [`app`] | 应用对象与启动流程 | `main.cpp` |
//!
//! 读代码的建议：
//!
//! 1. 先看 [`model`] 和 [`db`]，数据长什么样都在这里；
//! 2. 服务层都建立在 [`db`] 之上，按用途分三组——取资料（[`meta`]，下面是
//!    [`vndb`] 和 [`touchgal`]，加上 [`cover`]）、云存档（[`webdav`] 和 [`sync`]）、
//!    启动与计时（[`launcher`] 和 [`playtime`]）；
//! 3. 这些服务的函数都是阻塞的，放到后台线程里跑，结果靠 [`http::run_async`]
//!    交回界面线程；
//! 4. 最后看 [`ui`]，它把上面这些拼成界面。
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
//! | [`http`] | HTTP client plus helpers for moving work off the UI thread | `Http.cpp` |
//! | [`vndb`] | Metadata from VNDB | `VndbClient.cpp` |
//! | [`touchgal`] | Metadata from TouchGal | `TouchGalClient.cpp` |
//! | [`meta`] | Single entry point for metadata: the shared entry type, picking the source by setting | `MetaSource.cpp`, `VndbEntry` |
//! | [`cover`] | Cover cache | `CoverCache.cpp` |
//! | [`webdav`] | WebDAV client | `WebDavClient.cpp` |
//! | [`sync`] | Packing saves and syncing them to the cloud | `SyncService.cpp` |
//! | [`launcher`] | Finding and launching the engines | `GameLauncher.cpp` |
//! | [`scanner`] | Finding games on disk and guessing titles when adding | that part of `AddGameDialog.cpp`, `BatchImportDialog.cpp` |
//! | [`playtime`] | Playtime tracking | `PlaytimeTracker.cpp` |
//! | [`ui`] | The UI (GtkBuilder templates + Rust) | `AppWindow.cpp`, the pages and dialogs |
//! | [`app`] | Application object and start-up | `main.cpp` |
//!
//! Suggested reading order:
//!
//! 1. [`model`] and [`db`] first: what the data looks like is all there;
//! 2. the services all build on [`db`] and fall into three groups by purpose:
//!    fetching data ([`meta`], with [`vndb`] and [`touchgal`] below it, plus
//!    [`cover`]), cloud saves ([`webdav`] and [`sync`]), and launching and
//!    timing ([`launcher`] and [`playtime`]);
//! 3. the functions of these services block and run on background threads;
//!    their results come back to the UI thread through [`http::run_async`];
//! 4. [`ui`] last: it assembles the rest into the interface.

pub mod app;
pub mod cover;
pub mod db;
pub mod http;
pub mod i18n;
pub mod launcher;
pub mod meta;
pub mod model;
pub mod paths;
pub mod playtime;
pub mod scanner;
pub mod settings;
pub mod sync;
pub mod touchgal;
pub mod ui;
pub mod vndb;
pub mod webdav;

/// 只在测试里编译的工具，见该文件的说明。
/// Helpers compiled for tests only; see the file.
#[cfg(test)]
mod testsupport;
