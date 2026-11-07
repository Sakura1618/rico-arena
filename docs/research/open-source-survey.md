# 开源调研报告（M0）

日期：2026-11-07。结论：没有可作基座的同类项目，可复用的是基础库和设计模式。自研内核和自研 PPO 的决定都有实测依据。候选清单和许可证见计划书的"开源调研"一节，本文只记录 M0 新增的实测和结论。

## 实际运行过的项目

机器：Ryzen 7 9800X3D、RTX 5090 D。

| 项目 | 版本 | 测试内容 | 结果 | 结论 |
| --- | --- | --- | --- | --- |
| 定点内核原型 | `spikes/kernel-fixed-point` | 2 人对局，单线程，含简化规则和重置 | 6,807,821 tick/s | 路线成立 |
| Box2D v3 | dd8bd3f，gcc -O3，4 子步 | 同类场景，只含物理 | 199,882 tick/s | 只作对照 |
| Rapier | 0.36.1，`enhanced-determinism` | 同类场景，只含物理 | 155,971 tick/s | 只作对照 |
| 参考引擎 | 9aefc38，Node 24.22.1 | 2 人对局，单线程，完整规则 | 67,038 tick/s | 基线 |
| Wasmtime | 50.0.1 | fuel 开销与确定性 | 开销 4.5%，用量两次相同 | 依赖 |
| PyTorch | 2.15.0+cu132，WSL2 | sm_120 支持，bf16 矩阵乘 | 正常 | 依赖 |
| PyO3 + rust-numpy | 最新版 | 端到端 PPO 吞吐 | 214 万～348 万步/秒 | 依赖 |
| acorn | 8.x | JS 源码插桩计量 | 开销 9%～14%，用量确定 | 依赖 |

场景不完全相同：定点原型包含简化规则、子弹死亡和世界重置，两个物理引擎不含这些。对比只说明量级。

## 没有运行的项目

| 项目 | 做了什么 | 没运行的原因 | 结论 |
| --- | --- | --- | --- |
| PufferLib | 读了构建脚本和环境接口 | 构建需要 nvcc，环境要用 C 写成 `puf_step` 等接口并编译进训练程序 | 不作依赖，借鉴思路 |
| impulse_wars | 读了观测和脚本对手代码 | 依赖上一项的构建 | 借鉴观测设计 |
| RocketSim | 读了 README 和公开基准 | 需要 CMake，公开数据已够用 | 借鉴路线 |
| EnvPool、Sample Factory、CleanRL | 未运行 | 自研 PPO 已超过验收线 | 借鉴设计 |
| Tank Royale | 读了 schema 和对局规则 | 协议设计参考，无需运行 | 借鉴 |
| Battlecode、kaggle-environments、Halite、Dimensions、OpenSpiel | 读了文档 | 设计参考，无需运行 | 借鉴 |
| skillratings | 核对了源码目录 | M4 才接入 | 依赖，含 Elo、Glicko-2、TrueSkill、Weng-Lin |

## 本阶段的新发现

- **通用物理引擎到不了验收线**：Box2D v3 和 Rapier 单线程都在 20 万 tick/s 以内，还不含游戏规则。M2 要求单线程 100 万 tick/s。
- **PufferLib 不是可 pip 接入的库**：当前主线把环境编译进 CUDA 训练程序。接入要用 C 接口重写绑定并安装 CUDA 工具链，而自研 PPO 已有 2 倍以上余量。
- **训练瓶颈随配置移动**：轻配置下环境占 40%，重配置下 PPO 更新占 48%。内核不是唯一瓶颈，M3 要一起优化。
- **批量计量有绕过漏洞**：循环里批量结算 gas 后，bot 吞掉预算异常就能无限运行。`catch` 入口检查预算后已修复，M4 要保留这个回归测试。
- **Rapier 文档已更新**：`enhanced-determinism` 只与 `simd8` 互斥，可与 `parallel` 并用。
