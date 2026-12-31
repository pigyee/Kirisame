# 构建与打包

本文介绍如何在 Linux 上从源码构建 Kirisame、生成 AppImage 和 deb 安装包，以及如何运行测试。只想玩游戏的话不需要读这篇，直接下载 AppImage 即可。

## 目录结构

| 目录 | 内容 |
| --- | --- |
| `engine/krkr/` | Kirikiroid2 引擎移植。`core/`、`plugins/` 是按各自 `Android.mk` 编译的引擎与插件源码，`platform/` 是 Linux 宿主层，`compat/` 是原源码引用但公开树中不存在的头文件，`tools/` 是字体资源检查和 `.csd` 转 `.csb` 的工具 |
| `engine/ons/` | ONS 引擎（OnscripterYuri）的接入层，见其中的 `README.md`；上游源码在构建时拉取到 `third_party/onsyuri/` |
| `library/` | GTK4 游戏库前端 `kirisame-library`：C++ 实现在 `library/cpp/`，Rust 实现在 `library/src/` 和 `library/ui/`，由 `KR2_LIBRARY_IMPL` 选择，默认 Rust，可回退到 C++ |
| `resources/` | 引擎界面资源（`resources/krkr/`）和图标 |
| `packaging/` | AppImage、deb、pacman、rpm 打包脚本，桌面入口和 Flatpak 清单 |
| `scripts/linux/` | 依赖安装、第三方源码拉取、构建和检查脚本 |
| `tests/` | 组件、插件、打包回归测试和测试用游戏 |
| `tools/` | XP3 提取工具 |
| `third_party/` | 构建时下载的第三方源码，不入库 |
| `build/` | 构建输出：`build/linux` 是引擎和游戏库前端，`build/tests/` 是各测试的构建目录 |

## 环境要求

- x86_64 Linux，推荐 Ubuntu 24.04 或更新的 Debian/Ubuntu 系发行版（游戏库前端 `kirisame-library` 需要 GTK 4.12 和 libadwaita 1.5，Ubuntu 22.04 的 GTK 4.6 / libadwaita 1.2 太旧）
- CMake 3.13+、GCC（或 Clang）、Python 3、git、curl、tar、unzip、make、sha256sum
- ONS 引擎（`onsyuri`）需要 `SDL2_ttf`、`SDL2_image`、`SDL2_mixer` 和 lua 的开发包；缺少时构建会打印警告并跳过 ONS 引擎，产物无法运行 ONS 游戏（细节见 [engine/ons/README.md](../engine/ons/README.md)）
- 默认的 Rust 前端需要当前 stable Rust 和 Cargo。Debian/Ubuntu 的系统依赖脚本不安装 Rust 工具链；请单独通过 [rustup](https://rustup.rs/) 或其他方式安装，并确保 `cargo`、`rustc` 在 `PATH` 上。显式选择 C++ 回退时不需要 Rust 工具链。

Debian/Ubuntu 可以用脚本一次装好所有依赖。脚本会通过 `apt-get` 修改系统软件包，执行前请先确认：

```sh
./scripts/linux/install-deps-debian.sh
```

其他发行版请参考脚本中的包列表安装对应的开发包。

## 构建

```sh
./scripts/linux/build.sh -DCMAKE_BUILD_TYPE=Release
./build/linux/bin/kirisame
```

`build.sh` 依次完成以下工作：

1. 运行 `fetch-thirdparty.sh`，把 Cocos2d-x 3.17.2 及其预编译依赖、7-Zip、UnRAR 和 blend2d 下载到 `third_party/`，每个压缩包都会校验 SHA-256。
2. 如果系统的 FFmpeg 是 5.0 或更新版本（视频模块依赖的接口在 5.0 中被移除），或系统没有 FFmpeg，则调用 `build-ffmpeg4.sh` 构建一份私有的 FFmpeg 4.4.5。
3. 用 `patch-cocos2dx.py` 给 Cocos2d-x 打上引擎依赖的接口补丁（可重复执行），然后配置并编译整个项目。

传给 `build.sh` 的参数会原样交给 CMake。并行编译数由环境变量 `KR2_BUILD_JOBS` 控制（默认 2），构建目录由 `BUILD_DIR` 指定（默认 `build/linux`）。

## CMake 选项

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `KR2_THIRD_PARTY` | `third_party/` | 第三方源码目录 |
| `KR2_COCOS2DX_ROOT` | `third_party/cocos2d-x` | Cocos2d-x 3.17.2 源码目录 |
| `KR2_DEFAULT_FONT` | 自动检测 | 界面字体，必须同时覆盖 CJK 和拉丁字形，否则资源检查失败 |
| `KR2_BUILD_UI_RESOURCES` | ON | 构建时把 Cocos Studio 的 `.csd` 布局转换为 `.csb` |
| `KR2_WITH_BLEND2D` | ON | 使用 blend2d 构建 `layerExDraw.dll` |
| `KR2_WITH_JXR` | OFF | 启用 JPEG XR 解码（需要 `libjxr-dev`） |
| `KR2_FORCE_BUNDLED_UNRAR` | OFF | 即使系统提供 libunrar 也使用自带的 UnRAR |
| `KR2_BUNDLE_FFMPEG` | ON | 安装时把链接到的 FFmpeg 共享库一起复制 |
| `KR2_DEBUG_LINE_TABLES` | ON | 以 `-g1` 编译引擎代码，让崩溃报告能解析出函数名和行号 |
| `KR2_WHOLE_ARCHIVE` | ON | 以 `--whole-archive` 链接引擎和插件，保留自注册的插件与解码器 |
| `KR2_WRAP_MALLOC` | ON | 与 Android 版一样包装 `malloc` 等内存函数 |
| `KR2_LIBRARY_IMPL` | rust | 游戏库前端的实现：`rust`（需要 Cargo）、`cpp`（C++ 回退）或 `off`（不构建前端） |
| `KR2_WITH_ONSYURI` | ON | 构建捆绑的 ONS 引擎 `onsyuri`（需要 SDL2_ttf、SDL2_image、SDL2_mixer 和 lua 的开发包） |
| `KR2_ONSYURI_REQUIRED` | OFF | 无法构建 `onsyuri` 时让配置阶段报错，而不是跳过；CI 打包时为 ON |
| `KR2_PERMISSIVE` | ON | 放宽旧代码在新编译器上的部分诊断 |

默认用 Cargo 构建 Rust 前端，产物仍在 `build/linux/bin/kirisame-library`，游戏库数据无需迁移。旧的 CMake 构建目录会保留原来的选项，建议改用新的 `BUILD_DIR`，或重新配置时传 `-DKR2_LIBRARY_IMPL=rust`。回退到 C++ 时传 `-DKR2_LIBRARY_IMPL=cpp`。

只构建 Rust 前端而不构建引擎时，可以单独配置一棵构建树：

```sh
cmake -S . -B build/library-only -G Ninja -DKR2_LIBRARY_ONLY=ON
cmake --build build/library-only --target kirisame-library
KR2_REQUIRE_DISPLAY=1 cmake --build build/library-only --target kirisame-library-check
```

最后一条执行格式检查、Clippy 和单元/集成测试，需要 Python 3 和 GTK4 版的 `gtk4-broadwayd`（Ubuntu 24.04 的 `libgtk-4-bin`）。Rust 版的目录布局和截图测试见 [library/README.md](../library/README.md)。

如果 `.csd` 到 `.csb` 的转换出现问题，可以设置 `-DKR2_BUILD_UI_RESOURCES=OFF`，再用 `scripts/linux/import-apk-assets.sh` 从 Kirikiroid2 1.3.9 的 APK 中导入已发布的界面资源。此时字体、光标和 `.csb` 布局都需要齐全。

## 安装

```sh
cmake --install build/linux --prefix /usr/local
```

引擎及其私有运行库安装在 `lib/kirisame/` 下，`bin/` 中的 `kirisame` 是启动脚本，同时会安装桌面入口和图标；构建了 ONS 引擎时还会安装 `bin/onsyuri`。

## 打包

### AppImage

需要 `patchelf` 和官方的 [appimagetool](https://github.com/AppImage/appimagetool)：

```sh
APPIMAGE_EXTRACT_AND_RUN=1 APPIMAGETOOL=/absolute/path/appimagetool-x86_64.AppImage \
  ./packaging/package-appimage.sh
```

产物是 `dist/kirisame-x86_64.AppImage` 和 `dist/SHA256SUMS`。AppImage 内包含引擎、ONS 引擎（`usr/bin/onsyuri`）、界面资源、CJK 字体、光标、FFmpeg、FMOD 以及自动收集的运行库，使用主机的 glibc 和显卡驱动，不包含任何游戏。`bundle-appimage-libs.py` 会给 `usr/bin/` 下的程序写入指向运行库目录的 RUNPATH，并用 `ldd` 复核每个依赖都解析到包内或主机的 glibc/图形驱动库，再继续打包。捆绑的 GTK 图片加载器（gdk-pixbuf）缓存由 AppRun 在每次启动时用包内的 `gdk-pixbuf-query-loaders` 生成：gdk-pixbuf 只认绝对路径，而 AppImage 的挂载点每次都不同。最低 glibc 版本与构建环境一致，需要支持较旧发行版时请在对应的旧环境中构建。

打包前会检查字体的 CJK/拉丁字形、光标、编译后的界面布局和运行库是否齐全。输出目录可以用 `KR2_PACKAGE_DIR` 修改，已有构建目录用 `BUILD_DIR` 指定。打包脚本不会覆盖已存在的 AppDir，重复打包时请换一个输出目录或先清理 `dist/`。

### deb

在生成 AppImage 之后运行：

```sh
./packaging/package-deb.sh
```

它会复用同一个 AppDir，生成 `dist/kirisame_<版本>_amd64.deb`。安装包自带大部分运行库，glibc 和 OpenGL 驱动库使用系统版本（`libgl1`、`libopengl0`、`libegl1`、`libgles2`）。可以用 `KR2_DEB_VERSION` 和 `KR2_DEB_MAINTAINER` 覆盖版本号和维护者信息。

AppDir 的布局是为 AppImage 的私有目录准备的，装进 `/usr` 时脚本会做两处调整：GTK 前端本体移到 `/usr/lib/kirisame/kirisame-library`，`/usr/bin/kirisame-library` 变成启动脚本，像 AppRun 一样设置捆绑 GTK 所需的加载器、GSettings 和图标主题路径；捆绑的 `Adwaita`/`hicolor` 图标主题和 GSettings schema（含编译缓存）从 `usr/share` 移到 `/usr/lib/kirisame/share/`，否则 dpkg 会因为覆盖 `hicolor-icon-theme`、`adwaita-icon-theme`、`libgtk-4-1` 的文件而拒绝安装。`/usr/share` 下只保留 Kirisame 自己的桌面入口和图标。图片加载器缓存在打包时按安装路径（`/usr/lib/kirisame/lib/pixbuf-loaders.cache`）重新生成。

发行版的版权声明保存在 `usr/share/doc/kirisame/distro/<包名>/copyright`，不会占用系统软件包的文档路径。`package-deb.sh` 也会在打包暂存目录中迁移旧 AppDir 的版权声明，保留原 AppDir 不变。需要修复已有发布包时，可以解包后重新打包，无须重新编译引擎：

```sh
mkdir -p repaired-release/kirisame.AppDir
dpkg-deb -x kirisame_1.3.9_amd64.deb repaired-release/kirisame.AppDir
KR2_PACKAGE_DIR="$PWD/repaired-release" KR2_DEB_VERSION=1.3.9-1 \
  ./packaging/package-deb.sh
```

请发布新生成的 `.deb`；不要使用 `--force-overwrite` 绕过文件归属冲突。

## 测试

打包回归测试不需要构建引擎：用临时编译的小程序验证 `usr/bin` 下的程序只从包内加载运行库，检查版权声明和 GTK 资源的位置，并在临时根目录中用 dpkg 解包，验证已安装的系统包文件不会被覆盖：

```sh
python3 tests/linux/packaging_regressions.py
```

不需要完整构建引擎的组件测试：

```sh
./scripts/linux/check-components.sh
cmake -S tests/linux -B build/tests/components
cmake --build build/tests/components --parallel 2
ctest --test-dir build/tests/components --output-on-failure
```

插件测试（ncbind、psbfile、兼容插件、win32dialog）：

```sh
cmake -S tests/plugins -B build/tests/plugins -G Ninja
cmake --build build/tests/plugins
ctest --test-dir build/tests/plugins --output-on-failure
```

启动流程和 XP3 工具的回归测试：

```sh
python3 scripts/linux/check-startup.py
python3 tests/linux/xp3_tool_regressions.py
```

图形界面回归测试在 Xvfb 中启动引擎、截取真实的 X11 画面并模拟输入，需要 Xvfb、libX11 和 libXtst。安装了 `glxinfo`（mesa-utils）时会额外记录 OpenGL 信息，没有也不影响测试。例如：

```sh
python3 scripts/linux/gui-smoke.py --engine build/linux/bin/kirisame \
  --game tests/linux/games/startup-compat --output startup-test --seconds 7 \
  --require-log KIRISAME_STARTUP_COMPAT_TEXT_AND_BYTECODE_OK
```

`tests/linux/games/startup-compat-override` 用同样的方式检查游戏补丁能否覆盖引擎提供的默认值，对应的日志标记是 `KIRISAME_STARTUP_COMPAT_PATCH_OVERRIDE_OK`。

## 持续集成

`.github/workflows/build.yml` 在每次推送分支和拉取请求时运行组件测试、完整打包和 Rust 前端检查；它也声明了 `workflow_call`，供发版工作流复用。打包 job 以 `-DKR2_ONSYURI_REQUIRED=ON` 构建，并在打包后校验 AppDir 和 `.deb` 里都有 KiriKiri 引擎和 ONS 引擎 `onsyuri`，缺任何一个都会失败。Rust job 在 Ubuntu 24.04 上安装 GTK4/libadwaita 和 `gtk4-broadwayd`，运行 `fmt`、`clippy`、单元/集成测试和公开/私有 rustdoc。UI 集成测试设 `KR2_REQUIRE_DISPLAY=1`，没有无头显示时直接失败，避免 CI 假通过。

The Build workflow runs component tests, the full package build and Rust frontend checks on branch pushes and pull requests. It also exposes `workflow_call` for the release workflow. The package job builds with `-DKR2_ONSYURI_REQUIRED=ON` and, after packaging, verifies that both the AppDir and the `.deb` contain the KiriKiri engine and the ONS engine `onsyuri`. The Rust job uses Ubuntu 24.04 with GTK4/libadwaita and `gtk4-broadwayd`, then runs fmt, clippy, unit/integration tests and public/private rustdoc. UI integration tests set `KR2_REQUIRE_DISPLAY=1`, so a missing headless display fails rather than silently passing.

### Flatpak CI（手动触发）

在 GitHub Actions 的 **Flatpak → Run workflow** 中选择要构建的分支。这个工作流独立于 Build 和 Release，只读取本地打包清单 `packaging/flatpak/io.github.pigyee.Kirisame.yml`，不构建 Flathub 提交用的清单。成功后，在该次运行的 **Artifacts** 下载 `kirisame-flatpak-x86_64`，其中包含 `kirisame-<项目版本>-x86_64.flatpak` 和 `SHA256SUMS`。CI 会先安装 bundle 验证应用 ID、架构和 Rust 游戏库前端，不自动上传到 Release 或发布到 Flathub。

**当前前置条件：**维护者需要先手工更新本地清单：源码目录应指向当前仓库，metainfo 应从 `packaging/flatpak/` 安装，KDE SDK 要能使用匹配的 Rust SDK 扩展和 Cargo，并能在构建沙箱内取得锁定的 Cargo 和引擎依赖。条件不满足时，工作流会在检查或构建阶段失败，不产出 bundle。

### 草稿 Release / Draft releases

`.github/workflows/release.yml` 只在 `v*` 标签上运行（也可以手工选择已有标签重试）。它先检查标签是否匹配 `CMakeLists.txt` 的项目版本，再调用整个 Build workflow；Build 通过后将 AppImage 和 `.deb` 放进 **Draft Release**。它不会自动 Publish：发布说明、预发行标记以及 pacman/Flatpak 等额外资产由维护者在 GitHub 网页中补齐后手动 Publish。带 `-rc1`、`-beta2` 等后缀的标签会自动标为 pre-release。若同标签已有 Draft，只替换构建资产；若已是公开 Release，流程拒绝覆盖。

推送新标签前，请确认它指向包含两份工作流的提交。不要移动已有标签（例如已经发布的 `v1.3.9`）；应给下一版使用新版本号，或给当前项目版本使用尚未占用的预发行后缀。

`.github/workflows/release.yml` runs only for `v*` tags (or a manual retry using an existing tag). It validates the tag against the project version in `CMakeLists.txt`, calls the complete Build workflow, and places the AppImage and `.deb` in a **Draft Release**. It never publishes automatically: maintainers add release notes, the pre-release choice and any pacman/Flatpak assets in the GitHub web UI before publishing. Tags with `-rc1` or `-beta2` are marked pre-releases. An existing draft gets fresh assets; an already published release is never overwritten.
