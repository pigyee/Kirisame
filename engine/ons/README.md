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
- 需要开发包 `SDL2_ttf`、`SDL2_image`、`SDL2_mixer`，以及 lua（pkg-config 的 `lua.pc`，或 FindLua 能找到的 `liblua.a`/`liblua.so`）。缺少任何一个时只输出 `onsyuri disabled: ...`，构建照常进行。
- 满足条件时把 `third_party/onsyuri` 作为子目录加入构建（输出在 `<构建目录>/onsyuri/`），并随 `cmake --install` 安装到 `bin/onsyuri`。

Debian/Ubuntu 只提供 `liblua5.4.so`，没有名为 `lua` 的链接目标，上游的链接行会失败，所以 `install-deps-debian.sh` 和 CI 都不安装上述依赖，CI 产物因此不含 ONS 引擎。Arch 等发行版提供 `lua` 包，可以正常构建。

## 与游戏库前端的约定

`kirisame-library`（`library/`）发现游戏目录下有 `nscript.dat`、`script.nss`、`arc.nsa`、`arc.sa`、`arc.sar` 或 `nscript.tjs` 时，把该游戏判定为 ONS 引擎，并这样启动它：

```sh
cd <游戏目录> && onsyuri -r <游戏目录> --width <宽> --height <高> --fullscreen
```

`--width`、`--height`、`--fullscreen` 为可选。前端按以下顺序查找可执行文件：环境变量 `KIRISAME_ONSYURI` → 与前端同一目录下的 `onsyuri` → `PATH`。
