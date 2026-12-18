# library/ — kirisame-library（Rust 实现 / Rust implementation）

Kirisame 的 GTK4 游戏库前端。这个目录里有两套功能对等的实现，由根目录 CMake 的选项
`KR2_LIBRARY_IMPL` 选择，产物都叫 `kirisame-library`：

| 取值 | 实现 | 位置 |
| --- | --- | --- |
| `cpp`（默认） | C++17 | `cpp/` |
| `rust` | Rust + gtk4-rs + libadwaita-rs | `src/`、`ui/` |
| `off` | 不构建前端 | — |

The GTK4 game library front end of Kirisame. This directory holds two
feature-compatible implementations, selected by the root CMake option
`KR2_LIBRARY_IMPL`; both produce a binary named `kirisame-library`: `cpp`
(the default) in `cpp/`, and `rust` in `src/` and `ui/`.

> Rust 版还在移植中，功能尚未追平 C++ 版，所以默认值仍然是 `cpp`。
> The Rust implementation is still being ported and does not have feature
> parity yet, which is why the default stays `cpp`.

## 目录布局 / Layout

| 路径 | 内容 / Contents |
| --- | --- |
| `Cargo.toml`、`Cargo.lock` | 包定义与锁定的依赖版本。`Cargo.lock` 必须入库，CMake 用 `--locked` 构建。Package definition and locked dependency versions. `Cargo.lock` is committed on purpose; CMake builds with `--locked`. |
| `src/model.rs` | 数据结构：游戏、游玩记录、排序方式。Data structures: games, sessions, sort order. |
| `src/db.rs` | SQLite 数据库，表结构与 C++ 版相同。SQLite database; same schema as the C++ version. |
| `src/settings.rs` | 设置项的键名与读写。Setting keys and accessors. |
| `src/i18n.rs` | 中英文界面文字。English and Chinese UI strings. |
| `src/paths.rs` | 数据目录和文件的位置。Locations of the data directory and files. |
| `src/launcher.rs` | 查找并启动引擎可执行文件。Finding and launching the engine executables. |
| `src/http.rs` | HTTP 客户端，以及把工作挪到后台线程的工具。HTTP client, and helpers for moving work off the UI thread. |
| `src/vndb.rs`、`src/touchgal.rs`、`src/meta.rs` | 元数据来源（VNDB、TouchGal）和它们的统一入口。Metadata sources (VNDB, TouchGal) and their shared entry point. |
| `src/cover.rs` | 封面缓存。The cover cache. |
| `src/webdav.rs`、`src/sync.rs` | WebDAV 客户端；存档打包与云端同步。The WebDAV client; packing saves and syncing them. |
| `src/playtime.rs` | 游玩时长记录。Playtime tracking. |
| `src/testsupport.rs` | 只在测试里编译的工具：会记录请求的假 HTTP 服务器、临时目录。Test-only helpers: an HTTP server that records requests, scratch directories. |
| `src/app.rs` | 应用对象与启动流程。Application object and start-up. |
| `src/ui/` | 界面，一个控件一个模块：`common.rs`（各页面共用的小工具）、`cover.rs`（封面控件）、`game_card.rs`（卡片）、`library_page.rs`、`detail_page.rs`、`stats_page.rs`、`settings_page.rs`（四个页面）、`window.rs`（主窗口，持有计时器和封面缓存）。每个模块的说明里有一张表。UI, one module per widget: `common.rs` (helpers shared by the pages), `cover.rs` (the cover widget), `game_card.rs` (a card), `library_page.rs`, `detail_page.rs`, `stats_page.rs`, `settings_page.rs` (the four pages) and `window.rs` (the main window, owning the tracker and the cover cache). Each module's docs hold a table. |
| `ui/*.ui` | 界面控件的 GtkBuilder 模板，与 `src/ui/` 里的模块同名。GtkBuilder templates, named after the modules in `src/ui/`. |
| `tests/*.rs` | 集成测试：对着 `tests/library/webdav-test-server.py` 这个真的 WebDAV 服务器跑（`webdav.rs`、`sync.rs`），以及真的把窗口按模板建出来的冒烟测试（`window.rs`）。Integration tests against a real WebDAV server, `tests/library/webdav-test-server.py` (`webdav.rs`, `sync.rs`), plus a smoke test that builds the window from its templates for real (`window.rs`). |
| `CMakeLists.txt` | `KR2_LIBRARY_IMPL=rust` 时调用 cargo 的规则。The rules that drive cargo when `KR2_LIBRARY_IMPL=rust`. |

## 构建与测试 / Build and test

通过项目的构建脚本（推荐，与引擎一起构建）：

Through the project's build script (recommended; builds together with the engine):

```sh
./scripts/linux/build.sh -DKR2_LIBRARY_IMPL=rust -DCMAKE_BUILD_TYPE=Release
cmake --build build/linux --target kirisame-library-check   # fmt + clippy + test
```

只构建前端、不需要引擎时加 `-DKR2_LIBRARY_ONLY=ON`（不需要先运行 `fetch-thirdparty.sh`）。
Add `-DKR2_LIBRARY_ONLY=ON` to build only the front end; the engine is skipped
and `fetch-thirdparty.sh` is not needed.

直接用 cargo（产物在 `library/target/` 下，这个目录不入库）：

With cargo directly (output under `library/target/`, which is not committed):

```sh
cd library
cargo build --release
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

集成测试会自己启动 `tests/library/webdav-test-server.py`，所以需要 `python3`。
The integration tests start `tests/library/webdav-test-server.py` themselves, so
`python3` is needed.

窗口冒烟测试（`tests/window.rs`）真的把主窗口、三个页面和一个详情页按模板建出来，
需要一个能连上的显示（X11、Wayland）。窗口不会显示出来；没有显示时测试跳过，照常
算通过。要确认它真的跑了（比如 CI 里），设 `KR2_REQUIRE_DISPLAY=1`：这时打不开显示
直接判失败。
The window smoke test (`tests/window.rs`) builds the main window, its three
pages and a detail page from the templates for real, so it needs a display it
can open (X11, Wayland). No window is shown; without a display the test is
skipped and counts as passed. To make sure it really ran (in CI, say), set
`KR2_REQUIRE_DISPLAY=1`: then a display that cannot be opened fails the test.

代码使用 2024 edition，至少需要 Rust 1.85（实际验证过的版本是 1.100.1）；系统要有
GTK 4.12 与 libadwaita 1.5 的开发文件。
The code uses the 2024 edition and needs at least Rust 1.85 (the version it
has been verified with is 1.100.1); the development files of GTK 4.12 and
libadwaita 1.5 must be installed.

## 维护约定 / Conventions

- **注释是中英双语的**：中文在前、英文在后。模块开头的 `//!` 说明职责和取舍，对外
  接口有 `///`，函数里只给"为什么这样写"的地方加注释。
  **Comments are bilingual**: Chinese first, then English. The `//!` header of a
  module explains its responsibility and trade-offs, public items carry `///`,
  and functions only comment on the "why".
- **数据库与 C++ 版共用**：表结构、SQL 和字段含义都与 `library/cpp/Database.cpp`
  保持一致。`src/db.rs` 里有一个测试直接把 C++ 源码的建表语句抽出来逐字比对，改动
  任何一边都会让测试失败。
  **The database is shared with the C++ version**: schema, SQL and field
  semantics follow `library/cpp/Database.cpp`. A test in `src/db.rs` extracts
  the C++ schema from its source file and compares it character by character;
  changing either side fails the test.
- **模板与代码对应**：`.ui` 里的 `id` 与 Rust 结构体里同名的 `#[template_child]`
  字段对应。模板里不写需要翻译的文字，译文在控件的 `constructed()` 里用
  `i18n::tr()` 设置。
  **Templates match the code**: an `id` in a `.ui` file matches the
  `#[template_child]` field of the same name. Templates hold no translatable
  strings; they are set in the widget's `constructed()` with `i18n::tr()`.
- **页面不存窗口的引用**：页面用 `ui::common::ancestor_window` 顺着控件树找到主窗口，
  动作（启动游戏、同步存档、打开或移除游戏）都是窗口的公开方法，提示条也由窗口发出。
  侧栏每一项的 `name` 属性是页面名，`window.rs` 按它选择显示哪一页。
  **Pages keep no reference to the window**: a page finds it up the widget
  tree with `ui::common::ancestor_window`; actions (launching a game, syncing
  saves, opening or removing a game) are public methods of the window, which
  also shows the toasts. The `name` property of each sidebar entry is the page
  name, and `window.rs` picks the page by it.
- **控件只在界面线程上用**：控件类型不是 `Send`，后台任务的回调里只能带
  `ui::common::send_weak` 给出的弱引用，回到界面线程后再 `upgrade`。gdk-pixbuf 的
  `Pixbuf` 同样不是 `Send`，所以封面在后台线程解码后只把像素字节（`glib::Bytes`）
  交回来，纹理在界面线程上创建。
  **Widgets are only touched on the UI thread**: widget types are not `Send`,
  so a callback coming back from a background task may only carry the weak
  reference handed out by `ui::common::send_weak` and upgrade it back on the
  UI thread. gdk-pixbuf's `Pixbuf` is not `Send` either, so a cover decoded on
  a background thread comes back as pixel bytes (`glib::Bytes`) and the texture
  is created on the UI thread.
- **模板里要注意的几处 GTK 用法**（都有静态检查或在冒烟测试里验证过）：
  - 不用 `<layout>`（GtkGrid 的子控件定位）——它的写法在新旧 GTK 4 里正好相反
    （4.24 要写在 `<object>` 里面，之前的版本要写在 `<child>` 里）；定位交给
    `GtkBox` 和 `GtkSizeGroup`。`src/ui/mod.rs` 里有测试拦住它。
  - `GtkOverlay`、`AdwToolbarView` 在 gtk4-rs 里不能当父类，要用 `GtkBox` 包一层。
  - 导航页（`AdwNavigationPage`）不支持断点，详情页的"窄窗口"断点挂在主窗口上。
  **A few GTK details in templates** (each covered by a static check or the
  smoke test): `<layout>` (GtkGrid child positions) is not used because its
  syntax is reversed between old and new GTK 4 (4.24 wants it inside
  `<object>`, earlier versions inside `<child>`); positioning is left to
  `GtkBox` and `GtkSizeGroup`, and a test in `src/ui/mod.rs` rejects it.
  `GtkOverlay` and `AdwToolbarView` cannot be parents in gtk4-rs, so they sit
  inside a `GtkBox`. Navigation pages (`AdwNavigationPage`) do not support
  breakpoints; the detail page's "narrow window" breakpoint hangs off the main
  window.
- **服务层都是阻塞的**：联网、打包、解码都在后台线程里做，结果通过 `http::run_async`
  交回界面线程。后台任务等网络的时候不要占着共享数据库，否则界面线程下一次碰数据库
  就会卡住；各模块的说明写了怎么做（同步用 `SyncStore`，计时用 `db::with_shared`）。
  **The services block**: networking, packing and decoding run on background
  threads and hand their results back through `http::run_async`. A background
  task must not hold the shared database while it waits on the network, or
  the UI thread stalls the next time it touches it; each module's docs say
  how (`SyncStore` for syncing, `db::with_shared` for playtime).
- **设置走参数**：C++ 版从全局单例读设置，Rust 版把它们作为参数传入（通常是
  `&Database`），不碰全局状态也能测试。
  **Settings travel as arguments**: the C++ version reads them from global
  singletons; the Rust version takes them as parameters (usually `&Database`),
  so everything can be tested without global state.
- **错误是给人看的文字**：服务层的函数返回 `Result<_, String>`，里面的 `String` 可以
  直接显示给用户或写进同步日志，与 C++ 版一致。WebDAV 的失败信息固定是
  `<动词> <路径>: HTTP <状态码>`，同步服务靠 `HTTP 409` 这几个字识别冲突。
  **Errors are text for humans**: service functions return `Result<_, String>`
  and the `String` can be shown to the user or written to the sync log as is,
  as in the C++ version. A WebDAV failure always reads
  `<verb> <path>: HTTP <status>`; the sync service recognizes a conflict by
  the text `HTTP 409`.
