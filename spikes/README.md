# 一次性验证代码

这里的代码只用于验证计划书的技术路线，不是正式实现，不要在此基础上开发。计划书：<https://claude.ai/artifact/Sh8PLHohq2xdQ9ZBCxyPmN>

## kernel-fixed-point

全整数定点内核原型，用来测吞吐，并验证原生与 WASM 逐位一致。它没有武器，墙端是方头，坦克接触做了简化。

```bash
rustc --edition 2021 -C opt-level=3 -C codegen-units=1 -C lto=fat -C panic=abort main.rs -o spike.exe
./spike.exe
```

```bash
rustc --edition 2021 --target wasm32-unknown-unknown --crate-type cdylib -C opt-level=3 -C codegen-units=1 -C lto=fat -C panic=abort wasm_entry.rs -o spike.wasm
node run_wasm.mjs spike.wasm
```

2026-11-07 在 Ryzen 7 9800X3D、Rust 1.99.1 上的结果：

| 对局 | 线程 | 观测 | tick/s |
| --- | --- | --- | --- |
| 2 人 | 1 | 无 | 6,807,821 |
| 2 人 | 16 | 无 | 69,096,116 |
| 2 人 | 1 | 30Hz | 3,086,697 |
| 2 人 | 16 | 30Hz | 32,786,989 |
| 4 人 | 1 | 无 | 3,714,806 |
| 4 人 | 16 | 无 | 39,186,755 |
| 4 人 | 1 | 30Hz | 1,572,191 |
| 4 人 | 16 | 30Hz | 18,051,821 |

下列哈希在 O3、`target-cpu=native`、O1 加溢出检查、Node 内 WASM 四种构建下全部相同（各 500 万 tick）：

| 种子 | 人数 | 哈希 |
| --- | --- | --- |
| 42 | 2 | `f5eb3518c089f10d` |
| 42 | 4 | `e57add90b570f5aa` |
| 7 | 2 | `5031b8e9e820f01b` |
| 7 | 4 | `45fe472a1282d16c` |

## reference-baseline

参考项目引擎的吞吐基线，不运行 bot。参考项目是外部代码，要先浅克隆到项目外的临时目录，再把路径作为参数传入：

```bash
node bench.mjs <参考项目克隆路径> 6
```

2026-11-07 在提交 9aefc38、Node 24.22.1、单线程下的结果：

| 对局 | 档位 | tick/s |
| --- | --- | --- |
| 2 人 | 纯物理 | 67,038 |
| 2 人 | + 每 tick 全量观测 | 39,918 |
| 2 人 | + 结构化克隆 | 7,212 |
| 4 人 | 纯物理 | 41,947 |
| 4 人 | + 每 tick 全量观测 | 24,548 |
| 4 人 | + 结构化克隆 | 2,943 |

## rl-throughput

把内核原型批量化后接到 PyTorch，测包含 PPO 更新的端到端吞吐。在 WSL2 里运行，脚本只验证吞吐，不验证学习效果。

```bash
maturin develop --release
python train.py --envs 8192 --horizon 32 --iters 15
```

2026-11-07，PyTorch 2.15.0+cu132，RTX 5090 D，8192 局并行（16,384 个智能体），观测 260 维：

| 配置 | 每秒智能体步数 | 环境 | 传输 | 推理 | 更新 |
| --- | --- | --- | --- | --- | --- |
| 隐层 256，每批 1 轮 | 3,478,200 | 40% | 13% | 32% | 14% |
| 隐层 512，每批 4 轮 | 2,139,458 | 24% | 8% | 20% | 48% |

## js-gas

在 JS bot 源码里插桩计量算力。循环计入函数局部计数器，累计 4096 单位或退出循环时才结算，`catch` 入口再查一次预算，防止吞掉预算异常后继续运行。

```bash
pnpm install
node bench.mjs
```

结果：搜索型合成负载开销 9%～14%，最紧内循环 13%；冷启动和热启动的 gas 用量完全相同；虚拟时钟下限时搜索的迭代数两次相同。这些都是合成负载，尚未用真实 bot 测过。

## wasm-fuel

Wasmtime 50.0.1，用内核原型代替编译型 bot：fuel 开销 4.5%，两次运行用量完全相同，开启 fuel 后每秒 736 万 tick，每 tick 约 3,277 fuel。

## engine-compare

同一场景（7×5 迷宫、2 辆坦克、10 发带连续碰撞的子弹、60Hz、单线程），只含物理，不含规则，也不重置世界：

| 引擎 | tick/s | 每 tick |
| --- | --- | --- |
| Rapier 0.36.1，`enhanced-determinism` | 155,971 | 6.41 µs |
| Box2D v3（dd8bd3f，gcc -O3，4 子步） | 199,882 | 5.00 µs |
