# RicoArena 项目约定

计划书是最高依据：https://claude.ai/artifact/Sh8PLHohq2xdQ9ZBCxyPmN （用 Claude Docs 连接器读取，不要网页抓取）。

## 协作

- 全部由 Claude Code 实施，用户只在闸门 G0～G5 决策。技术选型自行决定，写明理由，记入 `docs/decisions/`。
- 必须问用户的事：G2 之后改变玩法的规则变动、验收线降级、费用或账号或第三方服务、对外发布、开源、改许可证。
- 里程碑结束写一页闸门报告到 `docs/reports/`，然后停下等决策，不跨闸门开工。
- 与用户沟通用中文。
- 旧 bot 适配已暂缓：首版不做，不运行参考项目的 bot。项目完成（G5）时必须提醒用户决定是否补做。

## 硬性约束

- 只对标 tanktrouble.com 的玩法机制。名称、美术、音效、地图全部原创，代码和文档对外不用原版名称。
- 不接触含原版内容的仓库的代码：`L-Shy-P/TankTrouble-Local`、`ghost-origin/TankTroubleAI`。无许可证的项目只读，GPL 项目不引入。
- 黑盒校准只保留测得的数值，不保存原版代码和资源。
- `arena-core` 只用整数运算：不用浮点，不用 `usize` 参与规则计算，不读时钟，不用平台相关随机数。所有计时是整数 tick。
- 规则变更先改 `docs/rulebook/`，再改实现，并升级 `KERNEL_VERSION`。内核数值只取 `docs/rulebook/params-v2.json` 的 kernel 整数，改完跑 `node scripts/check-rulebook.mjs`。
- 任何可能改变模拟结果的内核改动，都要用 `arena-check hashes` 重新生成 `crates/arena-check/golden-hashes.txt`，并重跑 10 亿 tick 模糊测试（命令见 `README.md`）。
- 内核必须对座位置换和左右、上下镜像精确对称：并列情况按集合处理，不按遍历顺序取第一个；除法一律向零取整。
- 内置 bot（`arena-ai` 的 `BasicBot`）和观测编码也只用整数决策。改 bot 行为要升级 `BOT_VERSION` 并重新生成黄金哈希（其中的 `bot-N` 行）；改观测的任何一维要升级 `OBS_VERSION` 并更新 `docs/ai/observation-v2.md`。
- 黑盒校准用内置浏览器时，浏览器面板必须保持显示，否则页面动画帧停止、测不到数据；测量方法和脚本见 `calibration/README.md`。
- 主分支只进 CI 全绿的提交。性能和确定性回归都算失败。
- `spikes/` 是一次性代码，只用来验证和对比，不在其上开发。
