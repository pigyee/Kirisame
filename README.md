<div align="center">
  <h1>Kirisame</h1>
</div>

![图标](https://github.com/pigyee/Kirisame/blob/main/icons/kirisame.png?raw=true)


一个原生运行在 Linux 桌面上的galgame游戏库，支持krkr ons两大引擎，GTK4界面
Kirisame 内置 [Kirikinux2](https://github.com/Comet387/Kirikinux2) [OnscripterYuri](https://github.com/YuriSizuku/OnscripterYuri)
参考 ReinaManager 的界面与功能），以子进程方式启动播放器，引擎零改动：

- 游戏库：封面网格、搜索、排序、游玩状态过滤
- 引擎自动识别：添加游戏时检测 KiriKiri / ONS（nscript.dat、arc.nsa 等），详情页展示
- VNDB 元数据补全：封面、名称、介绍、评分、开发商、发售日、标签
- 游玩时长自动记录，统计页展示总量与每游戏榜单
- WebDAV 云存档（Nextcloud / 坚果云 / InfiniCLOUD 等），游戏退出后可自动上传
- 深浅色模式切换（跟随系统 / 浅色 / 深色）
## 截图
![游戏库](https://github.com/pigyee/Kirisame/blob/main/docs/library.png?raw=true)
![记录](https://github.com/pigyee/Kirisame/blob/main/docs/record.png?raw=true)

## 安装

从 [Releases](https://github.com/pigyee/Kirisame/releases) 页面下载最新版本。
提供Flatpak,Appimage,pacman,deb,rpm五种安装包
目前只提供 x86_64 版本，其他架构自行编译
未来计划上架Flathub

## 从源码构建

在 Debian/Ubuntu 上：

```sh
./scripts/linux/install-deps-debian.sh
./scripts/linux/build.sh -DCMAKE_BUILD_TYPE=Release
./build-linux/bin/kirisame
```

构建脚本会自动下载 Cocos2d-x 3.17.2 等依赖，必要时还会编译一份私有的 FFmpeg 4.4.5。完整的构建选项、打包方法和测试说明见 [构建与打包](docs/building.md)。

## 文档

- [构建与打包](docs/building.md)
- [Linux 移植说明](docs/linux-port.md)：架构、启动流程、桌面界面、崩溃报告和环境变量
- [插件](docs/plugins.md)：内置插件和脚本调试工具
- [XP3 提取工具](tools/README.md)


### Star History

<a href="https://www.star-history.com/?repos=pigyee%2Fkirisame&type=date&legend=top-left">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=pigyee/kirisame&type=date&theme=dark&legend=top-left" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=pigyee/kirisame&type=date&legend=top-left" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=pigyee/kirisame&type=date&legend=top-left" />
 </picture>
</a>pigyee&type=date&legend=top-left" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=pigyee/pigyee&type=date&legend=top-left" />
 </picture>
</a>
