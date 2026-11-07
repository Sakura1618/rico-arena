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
