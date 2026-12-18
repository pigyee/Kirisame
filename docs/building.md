# 构建与打包

本文介绍如何在 Linux 上从源码构建 Kirisame、生成 AppImage 和 deb 安装包，以及如何运行测试。只想玩游戏的话不需要读这篇，直接下载 AppImage 即可。

## 目录结构

| 目录 | 内容 |
| --- | --- |
| `engine/krkr/` | Kirikiroid2 引擎移植。`core/`、`plugins/` 是按各自 `Android.mk` 编译的引擎与插件源码，`platform/` 是 Linux 宿主层，`compat/` 是原源码引用但公开树中不存在的头文件，`tools/` 是字体资源检查和 `.csd` 转 `.csb` 的工具 |
| `engine/ons/` | ONS 引擎（OnscripterYuri）的接入层，见其中的 `README.md`；上游源码在构建时拉取到 `third_party/onsyuri/` |
| `library/` | GTK4 游戏库前端 `kirisame-library`，当前实现位于 `library/cpp/` |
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
| `KR2_PERMISSIVE` | ON | 放宽旧代码在新编译器上的部分诊断 |

如果 `.csd` 到 `.csb` 的转换出现问题，可以设置 `-DKR2_BUILD_UI_RESOURCES=OFF`，再用 `scripts/linux/import-apk-assets.sh` 从 Kirikiroid2 1.3.9 的 APK 中导入已发布的界面资源。此时字体、光标和 `.csb` 布局都需要齐全。

## 安装

```sh
cmake --install build/linux --prefix /usr/local
```

引擎及其私有运行库安装在 `lib/kirisame/` 下，`bin/` 中的 `kirisame` 是启动脚本，同时会安装桌面入口和图标。

## 打包

### AppImage

需要 `patchelf` 和官方的 [appimagetool](https://github.com/AppImage/appimagetool)：

```sh
APPIMAGE_EXTRACT_AND_RUN=1 APPIMAGETOOL=/absolute/path/appimagetool-x86_64.AppImage \
  ./packaging/package-appimage.sh
```

产物是 `dist/kirisame-x86_64.AppImage` 和 `dist/SHA256SUMS`。AppImage 内包含引擎、界面资源、CJK 字体、光标、FFmpeg、FMOD 以及自动收集的运行库，使用主机的 glibc 和显卡驱动，不包含任何游戏。最低 glibc 版本与构建环境一致，需要支持较旧发行版时请在对应的旧环境中构建。

打包前会检查字体的 CJK/拉丁字形、光标、编译后的界面布局和运行库是否齐全。输出目录可以用 `KR2_PACKAGE_DIR` 修改，已有构建目录用 `BUILD_DIR` 指定。打包脚本不会覆盖已存在的 AppDir，重复打包时请换一个输出目录或先清理 `dist/`。

### deb

在生成 AppImage 之后运行：

```sh
./packaging/package-deb.sh
```

它会复用同一个 AppDir，生成 `dist/kirisame_<版本>_amd64.deb`。安装包自带运行库，只依赖主机的 glibc 和 `libgl1`。可以用 `KR2_DEB_VERSION` 和 `KR2_DEB_MAINTAINER` 覆盖版本号和维护者信息。

发行版的版权声明保存在 `usr/share/doc/kirisame/distro/<包名>/copyright`，不会占用系统软件包的文档路径。`package-deb.sh` 也会在打包暂存目录中迁移旧 AppDir 的版权声明，保留原 AppDir 不变。需要修复已有发布包时，可以解包后重新打包，无须重新编译引擎：

```sh
mkdir -p repaired-release/kirisame.AppDir
dpkg-deb -x kirisame_1.3.9_amd64.deb repaired-release/kirisame.AppDir
KR2_PACKAGE_DIR="$PWD/repaired-release" KR2_DEB_VERSION=1.3.9-1 \
  ./packaging/package-deb.sh
```

请发布新生成的 `.deb`；不要使用 `--force-overwrite` 绕过文件归属冲突。

## 测试

打包回归测试不需要构建引擎，会检查版权声明的位置，并在临时根目录中用 dpkg 解包，验证已安装的系统包文件不会被覆盖：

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

`.github/workflows/build.yml` 在每次推送分支和拉取请求时运行两个任务：`tests` 执行组件和插件测试，`package` 完整构建引擎并打包。全部成功时只上传 `kirisame-appimage` 和 `kirisame-deb` 两个产物；任一任务失败、取消或超时时，会上传该任务的整个工作区（`*-workspace`）用于排查。

## 发布

`.github/workflows/release.yml` 负责发布，并且只发成草稿：推送 `v<版本号>` 标签后，它先调用 Build 工作流完整构建一遍（测试不通过的标签不会得到 release），然后在 GitHub 上建一个与标签同名的草稿 release，附上 `kirisame-x86_64.AppImage` 和 `.deb`，说明文字是自上一个标签以来的提交列表。之后由人工补上 pacman 和 Flatpak 包（CI 不构建这两种）、写好发布说明，再在网页上点 Publish。标签带 `-rc1`、`-beta` 这类后缀时，草稿会预先勾选 pre-release。

标签必须与 `CMakeLists.txt` 里 `project(kirisame VERSION …)` 的版本一致，或者只多一个 `-` 后缀，否则工作流在开头就失败，免得草稿里装着别的版本号的包。对已经存在的标签也可以手动运行它（在 "Use workflow from" 里选该标签）：已经建过的草稿会被换成新构建的文件，已发布的 release 不会被改动。

所以发一版的步骤是：改 `CMakeLists.txt` 里的版本号并合并到 `main` → `git tag vX.Y.Z && git push origin vX.Y.Z` → 等 Build 全绿 → 在 Releases 页面编辑草稿并发布。
