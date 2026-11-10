# 0009 M7：安装包与干净环境验收

日期：2026-11-10。适用范围：M7 发布候选及之后的本地版本。状态：已决定（技术选型，Claude Code 自定）。

计划书 M7 的产出是“一键安装”，验收线是“干净环境一键启动，并跑完一局全流程”。需求基线写的是“本地优先，单机一键运行”。

## 安装包

| 事项 | 决定 | 理由 | 放弃的方案 |
| --- | --- | --- | --- |
| 形态 | 免安装压缩包：Windows 用 `.zip`，Linux 用 `.tar.gz`。解压后双击（Linux 上运行）`rico-arena`，服务启动并自动打开浏览器。“安装”就是解压 | 本地优先、单机运行，压缩包没有安装器的权限提示、注册表和卸载问题；删掉文件夹就卸载干净 | 安装器（MSI、Inno Setup）：多一套工具链，首版收益小。Docker 镜像：用户要先装 Docker，不算一键 |
| 内容 | 服务程序；网页应用；内置 bot、M3 和 M6 策略；Rust、C++ 基线 bot（WebAssembly）；TypeScript、Python 基线 bot 源码；JavaScript 运行时；Python SDK；赛季样例；使用说明；第三方许可清单；包清单 `rico-arena.json` | 四个功能区开箱可用，联赛有现成的对手 | 把网页打进程序：构建依赖网页先编好，`cargo build` 不能单独用 |
| 依赖 | 服务程序不依赖任何已装软件。WebAssembly bot、策略和内置 bot 由程序自己运行。JavaScript bot 要本机有 Node.js 22 以上，Python bot 要本机有 Python 3；缺哪个，网页就把对应的 bot 标成不可用并说明原因，其余功能照常 | 干净环境里核心流程完整可用；Node 和 Python 体积大，打进包里得不偿失 | 内嵌 Node（约 80 MB）：包体积翻几倍 |
| Windows 运行库 | 静态链接 C 运行库（`+crt-static`） | 干净的 Windows 不一定装了 VC++ 运行库，缺了程序直接打不开 | 要求用户先装运行库 |
| Linux 运行库 | 在 Ubuntu 22.04 上构建，依赖 glibc 2.35 以上 | Ubuntu 22.04、Debian 12 及更新的发行版都能直接运行 | musl 全静态：内存分配器慢，赛季在服务进程里跑，影响吞吐 |
| 数据目录 | 默认放在程序旁的 `data/`；那里不可写时改用用户目录（Windows `%LOCALAPPDATA%\RicoArena`，Linux `$XDG_DATA_HOME/rico-arena` 或 `~/.local/share/rico-arena`） | 免安装软件的习惯；放进只读目录也能运行 | — |
| 启动 | 从安装包启动时默认打开浏览器，`--no-browser` 关闭；端口已被另一个 RicoArena 占用时直接打开它的页面后退出 | 双击即用；重复双击不报错 | — |
| 构建 | 一条命令 `node scripts/package.mjs`，输出 `dist/rico-arena-<版本>-<平台>.<zip 或 tar.gz>` | 开发者一键出包；CI 用同一个脚本 | — |
| 版本号 | 工作区版本改为 `0.1.0-rc.1`；包清单记下版本、提交、内核、规则哈希、协议版本 | 发布候选的惯例；出问题时能从包上看出是哪次构建 | — |
| 第三方许可 | 打包时从依赖的源码目录收集许可证全文，写成 `THIRD_PARTY_LICENSES.txt`；遇到 GPL 类许可（含 AGPL、LGPL）构建失败 | 包里静态链接了 Rust 依赖、打包了 npm 依赖，分发时要附许可证全文；CLAUDE.md 规定 GPL 项目不引入 | 只列名称和许可证类型：不满足 MIT、Apache 的署名要求 |

## 干净环境验收

“干净环境”指没有 Rust、Node、Python 和项目源码的机器。验收脚本 `web/app/e2e/release.mjs` 对一台用安装包启动的服务跑全流程：

1. 一条命令启动服务，`/api/info` 报告的版本、内核和规则哈希与包清单一致，记录启动耗时。
2. 打开网页，真人用键盘对内置 bot 打完一回合，这一局的回放自动存到服务端。
3. 回放页打开这一局，浏览器内重算，全部周期哈希吻合。
4. 联赛页用内置 bot、M6 策略、Rust 和 C++ 基线开一个小赛季，跑完出天梯，任选一局作为回放打开并重算通过。
5. 训练页正常显示空状态。
6. 全程没有页面错误。

| 平台 | 干净环境 | 浏览器 |
| --- | --- | --- |
| Linux | CI 里的 `debian:12-slim` 容器：只有基础系统，没有任何开发工具；安装包解压进去，容器里只运行服务 | CI 主机上的 Chrome 通过映射的端口访问 |
| Windows | CI 的全新 Windows 机器，服务进程的 `PATH` 只留 `C:\Windows\System32` 和 `C:\Windows`，看不到 Rust、Node 和 Python | 同一台机器上的 Chrome |

两个平台都在每次推送时由 CI 跑，结果作为 M7 验收证据。本机另在 Windows 上用同样的方式复核一次。

## 不在本次范围

- 对外发布（GitHub Releases、网站下载）、开源和许可证：按约定由用户在 G5 决定。安装包只在本机和私有仓库的 CI 里产生。
- 代码签名：Windows 上从网上下载的未签名程序会被 SmartScreen 拦一次。签名证书要花钱，属于用户决定的事项，放进 G5 报告。
- 自动更新、macOS 包：首版不做。
</content>
</invoke>
