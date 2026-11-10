# RicoArena（暂定名）

规则确定、可复现的坦克 AI 竞技平台：强化学习与脚本 bot 同台对战，内核用 Rust 编写，同一份代码运行在训练、联赛和浏览器里。

当前阶段：M7 发布候选已完成（版本 0.1.0-rc.1，报告 `docs/reports/m7.md`，安全审查 `docs/reports/security-m7.md`，上线架构 `docs/online/architecture.md`），等待 G5 验收。规则书 v2（道具箱和七种武器）、内核 `KERNEL_VERSION` 4、协议 v2、观测 v2。计划书见 [Claude Docs](https://claude.ai/artifact/Sh8PLHohq2xdQ9ZBCxyPmN)。

| 路径 | 内容 |
| --- | --- |
| `crates/arena-core` | 确定性内核：规则、几何、地图生成、随机数、状态哈希，纯整数，`no_std` |
| `crates/arena-ai` | 寻路、视线、内置基础 bot、强化学习观测编码，纯整数，`no_std` |
| `crates/arena-batch` | 批量环境：多线程并行推进大量对局，观测直接写入调用方缓冲区 |
| `crates/arena-proto` | bot 协议 v1：由 `schemas/protocol-v1.json` 生成的定长消息 |
| `crates/arena-botrt` | bot 运行时：内置 bot、WebAssembly（fuel 计量）、Node 工作进程（gas 计量）、Python 子进程 |
| `crates/arena-replay` | 回放：种子、每次决策的量化动作、周期状态哈希，重算校验 |
| `crates/arena-league` | 联赛：赛程、并行跑局、评分、赛季报告；命令行工具 `arena-league` |
| `crates/arena-policy` | 训练出的策略当 bot 用：`.policy` 权重格式和不依赖 PyTorch 的前向计算 |
| `crates/arena-server` | 本地服务：托管网页应用，管理 bot、赛季、回放和训练目录（HTTP + WebSocket） |
| `crates/arena-check` | 模糊测试、性能基准、黄金哈希 |
| `crates/arena-wasm` | 浏览器绑定：网页应用、调试页和跨目标哈希比对 |
| `python/` | Python 包 `rico_arena`：批量环境绑定、Gymnasium 和 PettingZoo 接口、PPO 训练与评测 |
| `schemas/` | 协议定义（唯一来源），`scripts/gen-protocol.mjs` 生成各语言代码 |
| `sdk/` | Rust、C++、TypeScript、Python 的 bot SDK 和基线 bot，见 `docs/ai/bots.md` |
| `runtime/js/` | JavaScript/TypeScript bot 的工作进程和 gas 插桩 |
| `seasons/` | 赛季配置 |
| `docs/ai/` | AI 接口文档：观测格式、编写和运行 bot |
| `web/app/` | 网页应用（React + TypeScript + Vite）：真人对战、观战回放、联赛、训练监控，三套主题 |
| `web/debug/` | 试玩调试页的源码 |
| `web/styles/` | G3 的三套视觉原型（已移植进 `web/app`） |
| `docs/rulebook/` | 规则书、参数表、与参考项目的差异清单 |
| `calibration/` | 黑盒校准数据和测量脚本，只存数值 |
| `spikes/` | 一次性验证代码及实测结果，不在其上开发 |
| `docs/decisions/` | 技术决策记录 |
| `docs/research/` | 调研报告 |
| `docs/reports/` | 里程碑和闸门报告 |
| `scripts/` | 校验和构建脚本 |

## 常用命令

规则书、参数表和内核常量的一致性：

```bash
node scripts/check-rulebook.mjs
```

原生与 WASM 的黄金哈希比对：

```bash
bash scripts/check-hashes.sh
```

单线程吞吐（1v1 随机对局）：

```bash
cargo run --release -p arena-check -- bench
```

不变量模糊测试，开着整数溢出检查：

```bash
cargo run --profile fuzz -p arena-check -- fuzz --ticks 1e9
```

构建试玩调试页，生成可以直接双击打开的 `web/debug/dist/arena-debug.html`：

```bash
node scripts/build-debug-page.mjs
```

批量环境吞吐（全部核心，每个座位每次决策都算观测，随机动作；`--bots` 改由内置 bot 驾驶）：

```bash
cargo run --release -p arena-check -- batch --envs 4096 --steps 2000
```

## 联赛

协议生成文件是否最新：

```bash
node scripts/gen-protocol.mjs --check
```

构建基线 bot（C++ 需要 clang 和 lld），装好 JavaScript 运行时的依赖，然后跑一个赛季并重算全部回放。配置字段和输出见 `docs/ai/bots.md`：

```bash
cargo build --release --target wasm32-unknown-unknown --manifest-path sdk/rust/Cargo.toml
```

```bash
sh sdk/cpp/build.sh sdk/cpp/bots/basic.cpp sdk/cpp/build/basic.wasm
```

```bash
npm ci --prefix runtime/js
```

```bash
cargo run --release -p arena-league -- run seasons/smoke.json --out runs/smoke
```

```bash
cargo run --release -p arena-league -- verify runs/smoke
```

第一赛季（M6，规则见决策 0008）：`seasons/s1.json`，带武器的 1v1 和四人混战，六个确定计量的参赛者。同一份配置跑两次，用下面的脚本核对结果完全相同（墙钟耗时除外）：

```bash
cargo run --release -p arena-league -- run seasons/s1.json --out runs/s1
```

```bash
node scripts/compare-seasons.mjs runs/s1 runs/s1-again
```

M4 的验收赛季：`seasons/m4.json`（五个基线 bot）和 `seasons/m4-stress.json`（四个每次决策花掉约 0.9 ms 的压力 bot，先用 `sh sdk/cpp/build.sh sdk/cpp/bots/busy.cpp sdk/cpp/build/busy.wasm` 构建 C++ 那个）。

算力计量的换算系数用真实对局测。先录一个赛季里 JavaScript bot 收到的全部消息（`RICO_RECORD` 指向一个空目录；赛季里只放一个 JavaScript bot），再把录下的局重放给 bot：

```bash
RICO_RECORD=runs/js-record cargo run --release -p arena-league -- run seasons/smoke.json --out runs/rec
```

```bash
node runtime/js/bench.mjs runs/js-record sdk/ts/bots/basic.ts
```

```bash
cargo run --release -p arena-botrt --example wasm_rate -- runs/js-record sdk/rust/target/wasm32-unknown-unknown/release/basic_bot.wasm
```

`bench.mjs` 给出插桩前后每次决策的耗时、插桩开销和每微秒 gas，`wasm_rate` 给出每微秒 fuel。`node runtime/js/calibrate.mjs` 是合成负载，比真实 bot 高好几倍，只作参考。

## 网页应用（M5）

本地一键运行：先构建网页，再启动本地服务（默认 http://127.0.0.1:8770/ ，数据在 `data/`，训练目录自动找 WSL 的 `~/rico-runs`）：

```bash
npm ci --prefix web/app && npm run build --prefix web/app
```

```bash
cargo run --release -p arena-server
```

四个功能区：对战（真人打内置 bot、训练策略或上传的 bot，本地双人，键盘和手柄）、回放（时间轴拖动、弹道和击毁标注、bot 调试叠加、浏览器内重算校验）、联赛（bot 管理、开赛季、天梯和区间、对阵矩阵、每局回放）、训练（实时曲线、检查点、检查点对战）。主题下拉框或 T 键切换三套主题。

开发时用 Vite（`/api` 转发给本地服务）：

```bash
npm run dev --prefix web/app
```

端到端测试（本机的 Chrome；三套主题下跑完四个功能区并截图到 `web/app/e2e/out`）：

```bash
node web/app/e2e/run.mjs --base http://127.0.0.1:8770
```

不需要服务端的单文件版本（对战和回放可用），输出 `web/app/dist-single/index.html`：

```bash
npm run build:single --prefix web/app
```

训练保存检查点时会在旁边写出同名 `.policy`，联赛和网页直接加载；旧的 `.pt` 这样转换：

```bash
cd python && python -m rico_arena.train.export ../models/duel-m3.pt
```

本地服务只接受本机地址的请求，写操作和 WebSocket 只接受它自己页面发起的（见 `crates/arena-server/src/guard.rs`）：上传的 Python bot 不在沙箱里运行。

## 安装包（M7）

免安装压缩包（决策 0009）：解压后双击 `rico-arena`（Windows 上是 `rico-arena.exe`），服务启动并打开浏览器，不需要装任何其他软件。JavaScript 和 Python bot 分别要本机有 Node.js 22.18 以上、Python 3.8 以上，缺了只是对应的 bot 不可用。在本机构建当前平台的包（输出到 `dist/`，含第三方许可证全文，遇到 GPL 类依赖会失败）：

```bash
node scripts/package.mjs
```

验收：解压安装包，在干净环境里启动（Windows 上服务进程的 `PATH` 只留系统目录；Linux 上加 `--docker debian:12-slim` 在空白容器里运行），再用本机的 Chrome 打一回合、存回放、重算、跑小赛季：

```bash
node scripts/release-check.mjs --archive dist/rico-arena-0.1.0-rc.1-windows-x64.zip
```

第三方许可清单可以单独生成：`node scripts/third-party.mjs --out THIRD_PARTY_LICENSES.txt`。

## 主题（G3）

三套主题（`web/styles/blueprint`、`neon`、`diorama`）共用 `web/styles/engine.js`：它运行内核、读取输入、推进回合，每套主题只负责绘制，页面上随时可切换（“主题”下拉框或 T 键）。构建出三个页面 `web/styles/dist/arena-<主题>.html`，区别只在默认主题；本地预览：

```bash
node scripts/build-style-pages.mjs
```

```bash
node scripts/serve-styles.mjs
```

## Python 与训练

训练环境在 WSL2（Ubuntu 24.04，`~/rico-venv`，PyTorch + CUDA）。Python 包是一个独立的 Cargo 工作区，用 maturin 构建；把目标目录放在 Linux 文件系统里会快很多：

```bash
cd python && CARGO_TARGET_DIR=~/rico-target/py maturin develop --release
```

```bash
cd python && python -m pytest -q tests
```

PPO 自博弈训练，产出在 `--run` 目录（`log.jsonl`、`best.pt`、`latest.pt`）：

```bash
cd python && python -m rico_arena.train.ppo --run ~/rico-runs/duel --minutes 45 --epochs 3 --minibatches 8 --lr 6e-4
```

带道具箱和武器训练加 `--weapons`（M6 的强基线策略 `models/duel-m6.policy` 就是这样训出来的，见 M6 报告）。

对内置基础 bot 评测：种子成对、交换座位，分对称和随机地图、采样和取最大概率四种口径（带武器的加 `--weapons`）：

```bash
cd python && python -m rico_arena.train.evaluate ~/rico-runs/duel/best.pt --rounds 10000
```
