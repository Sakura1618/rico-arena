# RicoArena（暂定名）

规则确定、可复现的坦克 AI 竞技平台：强化学习与脚本 bot 同台对战，内核用 Rust 编写，同一份代码运行在训练、联赛和浏览器里。

当前阶段：M1 规则书与黑盒校准已完成，下一步是 M2 确定性内核。计划书见 [Claude Docs](https://claude.ai/artifact/Sh8PLHohq2xdQ9ZBCxyPmN)。

| 路径 | 内容 |
| --- | --- |
| `crates/` | Rust 工作区 |
| `docs/rulebook/` | 规则书、参数表、与参考项目的差异清单 |
| `calibration/` | 黑盒校准数据和测量脚本，只存数值 |
| `spikes/` | 一次性验证代码及实测结果，不在其上开发 |
| `docs/decisions/` | 技术决策记录 |
| `docs/research/` | 调研报告 |
| `docs/reports/` | 里程碑和闸门报告 |
| `scripts/` | 校验脚本 |

```bash
scripts/check-hashes.sh
```

```bash
node scripts/check-rulebook.mjs
```
