# RicoArena（暂定名）

规则确定、可复现的坦克 AI 竞技平台：强化学习与脚本 bot 同台对战，内核用 Rust 编写，同一份代码运行在训练、联赛和浏览器里。

当前阶段：M2 确定性内核已完成，等待 G2 试玩确认手感和规则。计划书见 [Claude Docs](https://claude.ai/artifact/Sh8PLHohq2xdQ9ZBCxyPmN)。

| 路径 | 内容 |
| --- | --- |
| `crates/arena-core` | 确定性内核：规则、几何、地图生成、随机数、状态哈希，纯整数，`no_std` |
| `crates/arena-check` | 模糊测试、性能基准、黄金哈希 |
| `crates/arena-wasm` | 浏览器绑定，供调试页和跨目标哈希比对使用 |
| `web/debug/` | 试玩调试页的源码 |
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
