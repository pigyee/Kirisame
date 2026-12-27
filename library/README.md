# library/ — kirisame-library（Rust 实现 / Rust implementation）

Kirisame 的 GTK4 游戏库前端。默认构建 Rust 版，C++ 实现保留作回退。用根目录 CMake 的
`KR2_LIBRARY_IMPL` 选择，产物都叫 `kirisame-library`：

| 取值 | 实现 | 位置 |
| --- | --- | --- |
| `rust`（默认） | Rust + gtk4-rs + libadwaita-rs | `src/`、`ui/` |
| `cpp`（回退） | C++17 | `cpp/` |
| `off` | 不构建前端 | — |

The GTK4 game library front end of Kirisame. The root CMake option
`KR2_LIBRARY_IMPL` selects the Rust default in `src/` and `ui/` or the C++
fallback in `cpp/`; both produce a binary named `kirisame-library`.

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
| `src/vndb.rs`、`src/meta.rs` | VNDB 客户端及元数据条目。The VNDB client and metadata entries. |
| `src/scanner.rs` | 从目录或 XP3 路径猜游戏标题、识别游戏文件，并扫描批量导入候选。Guesses titles, recognises game files and scans candidates for bulk import. |
| `src/cover.rs` | 封面缓存。The cover cache. |
| `src/webdav.rs`、`src/sync.rs` | WebDAV 客户端；存档打包与云端同步。The WebDAV client; packing saves and syncing them. |
| `src/playtime.rs` | 游玩时长记录。Playtime tracking. |
| `src/testsupport.rs` | 只在测试里编译的工具：会记录请求的假 HTTP 服务器、临时目录。Test-only helpers: an HTTP server that records requests, scratch directories. |
| `src/app.rs` | 应用对象与启动流程。Application object and start-up. |
| `src/ui/` | 界面，一个控件一个模块：`common.rs`（各页面共用的小工具）、`cover.rs`（封面控件）、`game_card.rs`（卡片）、`library_page.rs`、`detail_page.rs`、`stats_page.rs`、`settings_page.rs`（四个页面）、`match_pane.rs`（元数据搜索结果）、`add_game_dialog.rs`（添加游戏）、`batch_import_dialog.rs`（批量导入）、`window.rs`（主窗口，持有计时器和封面缓存）。每个模块的说明里有一张表。UI, one module per widget: `common.rs` (helpers shared by the pages), `cover.rs` (the cover widget), `game_card.rs` (a card), `library_page.rs`, `detail_page.rs`, `stats_page.rs`, `settings_page.rs` (the four pages), `match_pane.rs` (metadata search results), `add_game_dialog.rs` (Add Game), `batch_import_dialog.rs` (Import in Bulk) and `window.rs` (the main window, owning the tracker and the cover cache). Each module's docs hold a table. |
| `ui/*.ui` | 界面控件的 GtkBuilder 模板，与 `src/ui/` 里的模块同名。GtkBuilder templates, named after the modules in `src/ui/`. |
| `tests/*.rs` | 集成测试：`webdav.rs`、`sync.rs` 对着 `tests/library/webdav-test-server.py` 这个真的 WebDAV 服务器跑；`window.rs` 在测试自己启动的 `gtk4-broadwayd` 上走添加、导入、匹配和多选流程；`snapshots.rs` 画页面和对话框的离屏截图。 Integration tests: `webdav.rs` and `sync.rs` use the real WebDAV server in `tests/library/webdav-test-server.py`; `window.rs` exercises Add, Import, Match and selection flows on a `gtk4-broadwayd` started by the test; `snapshots.rs` renders offscreen page and dialog snapshots. |
| `tests/support/ui.rs` | 界面集成测试共用工具：临时数据目录、代理隔离、`gtk4-broadwayd` 无头显示、主循环等待、截图和 PNG 辅助函数。 Shared UI integration-test helpers: scratch data, proxy isolation, a headless `gtk4-broadwayd` display, main-loop waits, snapshots and PNG helpers. |
| `CMakeLists.txt` | `KR2_LIBRARY_IMPL=rust` 时调用 cargo 的规则。The rules that drive cargo when `KR2_LIBRARY_IMPL=rust`. |

## 构建与测试 / Build and test

通过项目的构建脚本（推荐，与引擎一起构建）：

Through the project's build script (recommended; builds together with the engine):

```sh
./scripts/linux/build.sh -DCMAKE_BUILD_TYPE=Release
cmake --build build/linux --target kirisame-library-check   # fmt + clippy + test
```

只构建前端时直接用根目录 CMake 配置 `-DKR2_LIBRARY_ONLY=ON`，不需要先运行
`fetch-thirdparty.sh`。已有的构建目录会记住之前选择的实现；要切换，建议新建构建目录，
或在配置时显式传入 `-DKR2_LIBRARY_IMPL=rust` 或 `-DKR2_LIBRARY_IMPL=cpp`。

Configure the root CMake project directly with `-DKR2_LIBRARY_ONLY=ON` to
build just the frontend without fetching engine dependencies. An existing
build directory remembers its selection; use a fresh one or reconfigure
with `-DKR2_LIBRARY_IMPL=rust` or `-DKR2_LIBRARY_IMPL=cpp` to switch.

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

窗口集成测试（`tests/window.rs`）会自己启动 `gtk4-broadwayd`，在看不见的 Broadway 显示上真的创建主窗口，并覆盖添加游戏、选择元数据、批量导入、匹配元数据和多选移除。测试用 `tests/support/ui.rs` 把 `XDG_DATA_HOME` 指到临时目录，并把 HTTP 代理挡到本机拒绝端口，不碰真实数据库和网络。没有 `gtk4-broadwayd` 时跳过；设 `KR2_REQUIRE_DISPLAY=1` 时缺少无头显示直接判失败。

The window integration test (`tests/window.rs`) starts `gtk4-broadwayd` itself and creates the real main window on an invisible Broadway display. It covers Add Game, picking metadata, Import in Bulk, Match metadata and batch removal. `tests/support/ui.rs` redirects `XDG_DATA_HOME` to a scratch directory and points HTTP proxies at a refusing local port, so it touches neither the real database nor the network. Without `gtk4-broadwayd` it is skipped; with `KR2_REQUIRE_DISPLAY=1`, a missing headless display fails the test.

离屏截图（`tests/snapshots.rs`）会画游戏库、多选模式、统计、设置、详情和 M4 对话框。图片不做像素对比；设 `KR2_SNAPSHOT_DIR` 可以保存 PNG 供目视检查：

```sh
KR2_SNAPSHOT_DIR=$PWD/build/kr2-snapshots cargo test --locked --manifest-path library/Cargo.toml --test snapshots -- --nocapture
```

The offscreen snapshot test (`tests/snapshots.rs`) renders the library, selection mode, stats, settings, detail page and M4 dialogs. Images are not pixel-compared; set `KR2_SNAPSHOT_DIR` to save PNGs for visual inspection. The helper uses `gtk4-broadwayd` rather than the GTK3 `broadwayd`.

代码使用 2024 edition。请使用当前 stable Rust 和 Cargo；锁定的依赖要求比
2024 edition 的最低版本更新的工具链。系统要有 GTK 4.12 与 libadwaita 1.5 的开发文件。

The code uses the 2024 edition. Use current stable Rust and Cargo; the
locked dependencies need a newer toolchain than the edition minimum.
Install the GTK 4.12 and libadwaita 1.5 development files.

## 元数据 / Metadata

Rust 版只通过 VNDB 搜索和刷新元数据。旧 TouchGal 游戏的资料、编号、WebDAV 存档目录和本地封面不做迁移；没有缓存的旧封面不再自动下载。旧的元数据来源设置保留在库里，Rust 不读取它。手动重新匹配旧游戏会写入新的 VNDB 编号，之后云同步会使用新编号对应的目录；不会搬动原目录的存档。

The Rust frontend only searches and refreshes metadata through VNDB. Existing TouchGal game details, IDs, WebDAV save paths and cached covers are left as they are. Missing legacy covers are not downloaded. The old source setting stays in the database and is ignored by the Rust frontend. Manually rematching a legacy game writes its new VNDB id; future syncs use the new directory without moving saves from the old one.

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
