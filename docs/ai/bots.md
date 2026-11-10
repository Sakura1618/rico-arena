# 编写和运行 bot

脚本 bot 可以用 Rust、C++、TypeScript/JavaScript、Python 编写，在联赛里和内置 bot、强化学习策略同台对战。协议版本 `API_VERSION` 2（加入道具箱和武器，规则书 v2），协议定义只有一份：`schemas/protocol-v2.json`，各语言的读写代码和常量由 `node scripts/gen-protocol.mjs` 生成，CI 检查生成文件是否过期。

## 一局怎么进行

联赛里一局就是一个回合（R-ROUND-009）。开局时 bot 收到一条 `Start`：模式、人数、自己的座位和阵营、整张地图（每格是否属于场地、横墙、竖墙三组位图）、本局随机种子、预算。倒计时结束后，每 2 tick（30 Hz）决策一次：bot 收到 `State`，返回 `Action`。

| 消息 | 内容 |
| --- | --- |
| `Start` | `api_version`、`kernel_version`、`rules_hash`、`seed`、`mode`、`players`、`seat`、`side`、`cols`、`rows`、`active[16]`、`hwall[17]`、`vwall[16]`、`decide_budget_us`、`start_budget_us`、`weapons`（本局开启道具箱） |
| `State` | `tick`、`play_ticks`、`overtime_ticks`、`timer`、`phase`、`players`、`skipped`、`crate_count`、`bullet_count`、`mine_count`、`tanks[4]`（位置、朝向、存活、阵营、得分、重生倒计时；存放的武器 `held[3]`、护盾剩余，以及只对自己给出的剩余次数 `ammo[3]`、激光定住、散弹冷却、加特林计时，别的坦克这几项为 0）、`bullets[384]`（位置、速度、剩余寿命、发射者、是否解除出膛保护、种类 `kind`、导弹朝向）、`crates[4]`（格子和武器种类）、`mines[48]`（只有可见的地雷：位置、主人、是否已被踩中） |
| `Action` | `move`、`turn`：-1024 到 1024 的整数；`fire`；`special`（武器预留，现在不起作用） |

长度单位是内核单位，1 格 = `CELL` = 1048576；角度一圈 65536，0 指向 +x，正方向转向 +y；速度是每 tick 的位移。观测只含真人在屏幕上能看到的信息（R-AI-003）。开火请求只在决策的第一个 tick 生效。

## 公平规则

- **预算**：每次决策有算力预算，开局另有一份。决策用完就跳拍：本次决策作废，沿用上一个动作的移动和转向，不开火；下一条 `State` 的 `skipped` 为 1。开局用完预算，bot 本局不再被调用：坦克原地不动，每次决策都记为跳拍，但不判负。只有崩溃、协议错误和非法动作（`move`、`turn` 超出 ±1024）判负。
- **计量**：WebAssembly 用 Wasmtime 的 fuel，JavaScript 用插桩 gas，都是确定计量，同样的输入用量相同；Python 是本地信任代码，用 bot 进程内测得的墙钟时间（`perf_counter`）对照同一份预算，超出就跳拍。另有兜底：Python 决策 50 毫秒没有回音就跳拍，5 秒没有任何回音判负；JavaScript 一次调用 5 秒没有回音（计量看不到的内置函数里卡住）判负。赛季配置里的 `fuel_per_us`、`gas_per_us` 把预算换算成各运行时的单位。
- **复现**：WebAssembly 和 JavaScript 是严格复现（JavaScript 要同一 Node/V8 版本和同一份运行时，两者都记入赛季清单）；Python 限同机同版本。JavaScript 的例外：计量看不到内置函数内部的工作，深递归在多深处栈溢出取决于 JIT，依赖这两点的代码不保证复现。所有对局都可以按回放逐位重算。
- **隔离**：WebAssembly 没有 WASI、没有时钟，只有一个限长日志导入。JavaScript 每局一个新的 V8 上下文，全局对象是上下文自己的普通对象：没有 `require`、`process`、`import()`、`eval`、`new Function`，全局对象上没有运行时自己的名字；`Date` 和 `performance` 随 gas 走，拿不到真实时钟，`Math.random` 按种子；时区固定 UTC，`toLocaleString` 等默认 en-US；没有 `Intl`、`WeakRef`、`FinalizationRegistry`、`Atomics.wait`；异常栈只列 bot 自己的帧（`at 函数名 (bot:行号)`）。bot 代码是严格模式，给未声明的名字赋值会报错。每个座位用自己的 Node 工作进程，一个 bot 卡死被杀不会连累同局的另一个。工作进程开着 Node 的权限模型（Node 22.13 起）：只能读运行时自己的文件和 TypeScript SDK，不能写文件、启动子进程或加载原生扩展；bot 源码由联赛随打开请求发过去，不由工作进程读盘。这是 V8 上下文之外的第二层，网络不在限制之内。Python 每局一个子进程，没有沙箱，能做本机用户能做的一切，只运行你信任的 Python bot。

## 各语言

| 语言 | 运行时 | SDK | 基线 bot | 构建 |
| --- | --- | --- | --- | --- |
| Rust | WebAssembly | `sdk/rust/rico-bot`：`Bot` trait、`export_bot!`，附带内核同款的寻路、视线、整数角度 | `sdk/rust/basic-bot` | `cargo build --release --target wasm32-unknown-unknown --manifest-path sdk/rust/Cargo.toml` |
| C++ | WebAssembly | `sdk/cpp/rico_bot.h`：`RICO_BOT(类名)`、`rico::log`、不依赖 libm 的数学函数；不用标准库 | `sdk/cpp/bots/basic.cpp` | `sh sdk/cpp/build.sh sdk/cpp/bots/basic.cpp out.wasm`（clang 和 lld） |
| TypeScript / JavaScript | Node 工作进程 | `sdk/ts/src/bot.d.ts`（类型）；运行时提供全局 `rico`（常量）和 `log` | `sdk/ts/bots/basic.ts` | 不用构建，联赛直接加载 `.ts` 或 `.js` |
| Python | 子进程 | `sdk/python/rico_bot`：`act()`、消息类型、常量 | `sdk/python/bots/basic.py` | 不用构建 |

各语言的基线 bot 是同一套策略（基线 v1，没有为武器改写：路过道具箱会顺手拾取，开火键交给存放的武器）：躲直线来袭的子弹；能直线看到最近的敌人（按路径距离）就瞄准、开火（自己在场的子弹不超过 2 发）、保持中等距离；看不到就沿最短路径追；没有进展就短暂后退。

实现上有两处不同，所以 Rust 版的表现和另外三种不一样（M4 基线赛季：Rust 版自杀率 3.9%，另外三种 13%～14%；平局也少得多）：

- 视线判断：Rust 版用 SDK 自带的、内核和内置 bot 同款的精确判断（子弹半径的圆沿直线扫过是否碰墙）；C++、TypeScript、Python 版在三条平行射线上每 1/16 格采样、检查是否跨过墙，会漏掉子弹擦过墙端的情况，偶尔朝墙角开火、被自己的反弹打中。这是主要原因：只把 Rust 版换成三射线判断，自杀率就从 3.6% 升到 10.2%。
- 躲弹：Rust 版把最近接近时间截断成整数 tick，另外三种用实数。两处都换成和另外三种一样之后，Rust 版的各项统计与 C++ 版一致。

最小例子：

```rust
#![no_std]
use rico_bot::{action, Action, Bot, Start, State};
struct Spin;
impl Bot for Spin {
    fn start(_: &Start) -> Self { Spin }
    fn decide(&mut self, s: &State) -> Action { action(0, 1024, s.tick % 60 == 0) }
}
rico_bot::export_bot!(Spin);
```

```cpp
#include "rico_bot.h"
struct Spin {
  void start(const rico::Start&) {}
  rico::Action decide(const rico::State& s) { return rico::act(0, 1024, s.tick % 60 == 0); }
};
RICO_BOT(Spin)
```

```ts
function decide(s: { tick: number }) {
  return { move: 0, turn: 1024, fire: s.tick % 60 === 0 };
}
```

```python
from rico_bot import act

def decide(state):
    return act(turn=1024, fire=state.tick % 60 == 0)
```

TypeScript 只能用可擦除的语法（类型、接口；不能用 enum、namespace），bot 文件运行时不能 import；在严格模式下运行；名字以 `__` 开头的标识符留给运行时。Python bot 用 `print` 输出的内容进入对局日志。

## 运行赛季

```bash
cargo build --release -p arena-league
./target/release/arena-league run seasons/smoke.json --out runs/smoke
./target/release/arena-league verify runs/smoke
```

赛季配置（JSON）：

| 字段 | 含义 | 默认 |
| --- | --- | --- |
| `name`、`seed` | 赛季名和种子 | 必填 |
| `bots` | 参赛 bot：`id`、`runtime`（`builtin`、`policy`、`wasm`、`js`、`python`）、`path`（相对赛季文件）、`version` | 必填 |
| `duel` | `games`：1v1 局数，成对种子加换座排满所有配对；`symmetric`：只用中心对称地图；`weapons`：开启道具箱和武器 | 无 |
| `ffa` | `weapons`：开启道具箱和武器；`games`：4 人混战局数，轮换组合和座位 | 无 |
| `budget_us` | `decide`、`start`：标称预算，微秒 | 1000、100000 |
| `fuel_per_us`、`gas_per_us` | 预算换算；第一赛季起官方值为 20000、1800（决策 0008） | 24000、1500 |
| `threads` | 并行线程数，0 为全部核 | 0 |
| `node`、`js_worker` | Node 可执行文件、JavaScript 工作进程 | `node`、`runtime/js/worker.mjs` |
| `python`、`python_sdk`、`python_decide_ms` | Python 命令、SDK 目录、单次决策的墙钟上限 | Windows `py -3`，其他 `python3`；`sdk/python`；50 |

JavaScript 运行时第一次使用前要装依赖：`npm ci --prefix runtime/js`。

输出目录里有 `manifest.json`（内核、规则哈希、协议、Wasmtime、Node/V8、JavaScript 运行时源码（`js_runtime`）、Python 版本和每个 bot 文件的 SHA-256）、`games.jsonl`（每局一行：结果、名次、判负原因、每个座位的统计）、`replays.bin`（全部回放）、`ratings.json` 和 `report.md`（1v1 用 Bradley–Terry 最大似然的 Elo 和 95% 区间、对阵矩阵，混战用 Weng–Lin 评分，两种模式的胜平负分开统计，以及存活时长、命中率、反弹击杀占比、自杀率、算力用量）。胜是独得第一，和对手并列第一算平；双方都判负的 1v1 记为各负一局，评分里按平局计。`verify` 重算每个回放的哈希，并核对 `games.jsonl` 里每局的种子、结束 tick、结果和判负座位与回放一致。

## 训练出的策略

强化学习训练出的策略以 `.policy` 文件参赛（运行时 `policy`，格式见 `crates/arena-policy`）。训练保存检查点时同时写出同名 `.policy`；旧的检查点用 `python -m rico_arena.train.export <checkpoint.pt>` 转换。策略和内置 bot 一样在宿主进程里运行、读真实世界状态（与协议消息同一份信息），每个头取概率最大的动作，不计算力。`models/duel-m6.policy` 是 M6 的强基线策略（观测 v2，带武器训练），对会用武器的内置 bot v2 取最大概率动作时胜约 91%，网页“本地对战”内置的就是它；`models/duel-m3.policy` 是 M3 的策略（观测 v1，不认识武器），对不带武器的内置 bot v1 胜率约 89%～91%，第一赛季里作为参照参赛。

## 在网页里用

本地服务（`cargo run --release -p arena-server`，见 README“网页应用”）把仓库里的 bot 都列出来：内置 bot、已构建的各语言基线 bot、`models/` 和训练目录里的 `.policy`。联赛页可以上传新 bot（`.wasm`、`.js`/`.ts`、`.py`、`.policy`），用它们开赛季；赛季的输出和 `arena-league run` 完全一样，放在 `data/seasons/<id>/`，可以用 `arena-league verify` 校验。

对战页里，内置 bot 和训练策略在页面的 WASM 里运行；上传的 bot 由本地服务运行，页面每个决策 tick 经 WebSocket 发 `State`、收 `Action`，预算和跳拍规则与联赛相同（100 ms 没回复就跳过这一拍）。真人的输入每 tick 读取，回放用格式 2 逐 tick 记录。
