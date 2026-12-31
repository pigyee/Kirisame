# engine/ons — ONS 引擎接入层

Kirisame 通过独立的可执行文件 `onsyuri` 运行 ONS 引擎（NScripter）游戏。本目录只包含把它接入 Kirisame 构建的 CMake 脚本；上游源码不在仓库中。

| 项目 | 内容 |
| --- | --- |
| 上游 | [YuriSizuku/OnscripterYuri](https://github.com/YuriSizuku/OnscripterYuri)（ONScripter 分支） |
| 固定版本 | `c8d053c1af1e80900974ee184d645b1bdf03bc74`（`scripts/linux/fetch-thirdparty.sh` 下载并校验 SHA-256） |
| 本地位置 | `third_party/onsyuri/`（不入库，被 `.gitignore` 忽略） |
| 许可 | GPL-2.0。`onsyuri` 以独立进程运行，与 AGPL-3.0 的 Kirisame 主体不构成同一程序 |

## 构建

```sh
./scripts/linux/fetch-thirdparty.sh
./scripts/linux/build.sh                 # 即 cmake -S . -B build/linux && cmake --build
```

`engine/ons/CMakeLists.txt` 由根 `CMakeLists.txt` 调用，产物是 `build/linux/onsyuri/onsyuri`，行为如下：

- 选项 `KR2_WITH_ONSYURI`（默认 `ON`）。
- 选项 `KR2_ONSYURI_REQUIRED`（默认 `OFF`）：为 `ON` 时，缺少依赖或上游源码会让 CMake 配置阶段直接报错，而不是跳过。CI 打包时传入 `ON`，打包后再校验 `onsyuri` 确实在 AppImage 和 `.deb` 里，避免再出现产物静默缺少 ONS 引擎的情况。
- 需要开发包 `SDL2_ttf`、`SDL2_image`、`SDL2_mixer`，以及 lua（pkg-config 的 `lua.pc`，或 FindLua 能找到的 `liblua.a`/`liblua.so`）。缺少任何一个时输出警告并跳过 `onsyuri`，构建照常进行。
- 满足条件时把 `third_party/onsyuri` 作为子目录加入构建（输出在 `<构建目录>/onsyuri/`），并随 `cmake --install` 安装到 `bin/onsyuri`。

Debian/Ubuntu 的 Lua 只有带版本号的 `liblua5.4.so` 和 `lua5.4.pc`，没有上游 Linux 链接行写死的裸库名 `lua`（等价于 `-llua`）。`CMakeLists.txt` 把 FindLua 找到的库登记成名为 `lua` 的导入目标：`target_link_libraries()` 会先解析同名目标，找不到才退回 `-l<名字>`，所以不用修改 `third_party` 里的上游源码。CI 的依赖脚本因此安装 `libsdl2-ttf-dev`、`libsdl2-image-dev`、`libsdl2-mixer-dev` 和 `liblua5.4-dev`，产物包含 ONS 引擎；Arch 的 `lua` 包自带 `liblua.so`，走的是同一条路径。

## 与游戏库前端的约定

`kirisame-library`（`library/`）发现游戏目录下有 `nscript.dat`、`script.nss`、`arc.nsa`、`arc.sa`、`arc.sar` 或 `nscript.tjs` 时，把该游戏判定为 ONS 引擎，并这样启动它：

```sh
cd <游戏目录> && onsyuri -r <游戏目录> --width <宽> --height <高> --fullscreen
```

`--width`、`--height`、`--fullscreen` 为可选。前端按以下顺序查找可执行文件：环境变量 `KIRISAME_ONSYURI` → 与前端同一目录下的 `onsyuri` → `PATH`。AppImage 里两者都在 `usr/bin/`，由“同一目录”规则找到；`.deb` 安装后前端本体在 `/usr/lib/kirisame/kirisame-library`（`/usr/bin/kirisame-library` 是启动脚本），`onsyuri` 在 `/usr/bin/onsyuri`，由 `PATH` 找到。`onsyuri` 和它用到的 SDL2、lua 等库随包一起分发，运行库目录由 RUNPATH 指向，不依赖系统安装这些库。
