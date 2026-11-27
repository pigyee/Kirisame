# Kirisame 游戏库(GTK4 前端)

`kirisame-library` 是 Kirisame 的 GTK4 游戏库前端,参考
[ReinaManager](https://github.com/huoshen80/ReinaManager) 的界面与功能设计。
引擎本身(`kirisame`/`kirisame` 播放器)未做任何改动:库应用以子进程方式
启动播放器,并负责元数据、时长统计与云存档。

## 功能

- **游戏库**:封面网格、搜索、排序(最近游玩/添加时间/名称/评分/时长)、
  玩玩状态过滤(未开始/在玩/通关/搁置)
- **双引擎**:添加游戏时自动识别 KiriKiri(xp3)与 ONS(目录含 `nscript.dat`、
  `script.nss`、`arc.nsa` 等);ONS 游戏以捆绑的 `onsyuri`
  (ONScripter-yuri,GPL-2.0)子进程启动,KiriKiri 游戏照旧走 `kirisame`。
  引擎查找顺序:环境变量 `KIRISAME_ONSYURI` → 应用同目录 → `$PATH`
- **VNDB 元数据**:添加游戏时按名称搜索 VNDB(api.vndb.org/kana),一键补全
  封面、双标题、介绍、评分、开发商、发售日、推定时长与标签;支持标题语言
  偏好与敏感封面隐藏;可选 API Token
- **游玩时长**:墙钟计时,10 秒心跳落库(崩溃最多丢 10 秒),会话历史、
  总时长/本周/本月统计与每游戏时长榜
- **WebDAV 云存档**:按每游戏 glob 范围同步存档(默认 `savedata*`、`save*`、
  `*.sav`、`Config*`、`kirisamePreference.xml`),mtime 比较新者胜,支持
  Nextcloud / 坚果云(应用密码)/ InfiniCLOUD 等标准 WebDAV 服务;可开启
  游戏退出后自动上传
- **深浅色模式**:跟随系统 / 浅色 / 深色(libadwaita)
- **界面语言**:跟随系统,中文/英文
- 多语言 UI 数据存于 `~/.local/share/kirisame/library/library.db`(SQLite)

## 数据位置

| 内容 | 路径 |
| --- | --- |
| 库数据库 | `$XDG_DATA_HOME/kirisame/library/library.db` |
| 封面缓存 | `$XDG_DATA_HOME/kirisame/library/covers/` |
| 引擎全局设置 | `~/.config/kirisame/.preference/GlobalPreference.xml`(未改动) |
| 崩溃日志 | `~/.local/share/kirisame/crash.log`(未改动) |

## 构建与运行

```sh
./scripts/linux/install-deps-arch.sh      # Arch/CachyOS
./scripts/linux/install-deps-debian.sh    # Debian/Ubuntu
./scripts/linux/fetch-thirdparty.sh       # cocos2d-x 等(库应用也用它的 rapidjson)

# 只构建库应用(无需 OpenCV / 引擎依赖):
cmake -B build-lib -G Ninja -DKR2_LIBRARY_ONLY=ON
ninja -C build-lib kirisame-library

# 全量构建(引擎 + 库):
./scripts/linux/build.sh                  # 产物在 build-linux/bin/

./build-lib/bin/kirisame-library         # 也可以直接跑
```

库应用定位播放器的顺序:`$KIRISAME_PLAYER` 环境变量 → 自身同目录的
`kirisame`/`kirisame` → `$PATH`。

## 测试

WebDAV 客户端有本地集成测试:

```sh
python3 -I tests/linux/library/webdav-test-server.py 8766 /tmp/kr2-dav-root/dav tester pass &
./build-lib/bin/kr2lib-webdav-test http://127.0.0.1:8766/dav tester pass
```

## 打包

deb / AppImage / Flatpak 三种产物都包含库应用:

- AppImage:AppRun 默认打开库应用;`--help`、`--size=`、`--fullscreen` 及
  游戏路径参数直接透传给播放器
- deb:`/usr/bin/kirisame-library` + `kirisame-library.desktop`
- Flatpak:`platform/linux/flatpak/io.github.pigyee.Kirisame.yml`,
  app id `io.github.pigyee.Kirisame`

## 架构说明

- GTK4 无法嵌入 GLFW/cocos 窗口(且 Wayland 下无 foreign-window 支持),
  所以库应用与引擎是两个进程;引擎侧零改动
- 启动参数沿用引擎 CLI:`kirisame <game-dir|archive.xp3> [--size=WxH]
  [--fullscreen]`(见 `platform/linux/LinuxMain.cpp`);ONS 游戏则为
  `onsyuri -r <game-dir> [--width W --height H] [--fullscreen]`
- 存档写在游戏目录内(引擎约定),云同步即按此目录的匹配范围上传
- 源码:`platform/linux/library/`;打包:`scripts/linux/package-*.sh`
