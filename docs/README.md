# 无人岛文档索引

当前进度见[开发计划](dev_plan.md)。S1 至 S6 保留各阶段历史验收。当前入口见[前向验收](tests_overview.md)与[近似清单](stubs.md)。P1–P5 回放和 P6/P7 单卡组调研属于历史材料，旧命令已停用。查机制时先读[术语](../GLOSSARY.md)与[机制说明](mechanism.md)，遇到冲突查[证据登记](intake.md)。

| 入口 | 内容 |
|---|---|
| [架构](../ARCHITECTURE.md) · [已采纳决策](adr/已采纳/) | 六个 crate、引擎契约与职责归属 |
| [台服 URA 小黑板](ura.md) | 启动与插件、行动和建设规划、待选事件建议、运气与操作收益、读档和局包回放 |
| [台服 umaapi 接入与验收](umaapi-bridge.md) | island-bridge 的启动、协议 v1、失败处理与六局回放 |
| [客户端与实录核对](client-evidence.md) | 两服主表、日服客户端判断、逐回合观测和六项疑点的证据边界 |
| [12 月 17 日完整对局](run-2026-12-17.md) | 78 回合行动、建设与评价、灵感归属、友情设施和比赛预览 |
| [mee1080/umasim 无人岛对照](umasim-comparison.md) | 日文笔记、272 条训练算例、实录差异与采用范围 |
| [历史 · S6 专项验收](s6-validation.md) | A–G 决策、逐类事件、独立复算、三组二期建设对照和复现方法 |
| [历史 · 模拟器分项验收](simulator-validation.md) · [机制核对](simulator-audit.md) | 已知结果输入、卡片边界、日台服友人样本、通用事件与赛事 |
| [历史 · P5 连续实录验收](p5-validation.md) | 单局 78 回合、训练直接实结、阶段错误定位及复现命令 |
| [历史 · P6、P7 与 S8 调研](next-research.md) | 事件生成、赛果、粉丝和插件帧的证据冲突及待确认建议 |
| [历史 · 与午式骏大祭的进度对照](matsuri-comparison.md) | 逐项能力、建设搜索规模、实时帧缺口与 S7 至 S9 验收建议 |
| [开发计划](dev_plan.md) · [当前待办](todo.md) | 开发顺序与通过条件 |
| [验收说明](tests_overview.md) · [四档基准](../benchmark/README.md) · [实录协议](capture_schema.md) | 阶段 2D 四档逐局对照、决策轨迹、估值与堆分配检查，保留历次验收记录 |
| [十三维 CMA-ES 搜索](ga_search.md) | 本机冒烟、Colab 轮询与回传、断点恢复、种子隔离和 Dev 门禁 |
| [2D 性能剖面](perf_profiling.md) | 固定根复现、阶段与整局计时、RACE 统计和分配红线 |
| [数值待核](stubs.md) · [口径记录](changelog.md) | 未核数值与已作决策 |
| [交接](handoff.md) · [协作规范](agents/) | 后续开发入口与工作约束 |

引擎接口以子模块源码为准。游戏行为按证据的实际覆盖范围判断，优先采用直接记录、游戏帮助和对应版本数据表。模拟器代码只能说明该实现采用的规则。`❓` 标记表示暂不能作为执行规则。
