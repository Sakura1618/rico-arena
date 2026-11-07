# RicoArena（暂定名）

规则确定、可复现的坦克 AI 竞技平台：强化学习与脚本 bot 同台对战，内核用 Rust 编写，同一份代码运行在训练、联赛和浏览器里。

当前阶段：M0 调研闭环与技术验证。计划书见 [Claude Docs](https://claude.ai/artifact/Sh8PLHohq2xdQ9ZBCxyPmN)。

| 路径 | 内容 |
| --- | --- |
| `crates/` | Rust 工作区 |
| `spikes/` | 一次性验证代码及实测结果，不在其上开发 |
| `docs/decisions/` | 技术决策记录 |
| `docs/research/` | 调研报告 |
| `docs/reports/` | 闸门报告 |
| `scripts/` | 校验脚本 |

```bash
scripts/check-hashes.sh
```
