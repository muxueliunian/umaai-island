# 无人岛架构

`umaai-island` 是独立 workspace，`umaai_next/` 是固定版本的 Git 子模块。引擎负责通用计算，岛上设施、计划与阶段属于本仓。接入原则见 [ADR-0001](docs/adr/已采纳/0001-已采纳-独立剧本仓与引擎边界.md)。

## 当前依赖

```text
island-cli ──┬── island-ai ── island-core ── umaai / umasim / umaai-core
             ├── island-core
             └── umaai-cli / umaai / umasim / umaai-core

island-sim ──┬── island-core
             └── umaai / umasim / umaai-core
island-tools     后续离线实验入口
island-launcher  版本查询，尚未配置发布渠道
```

[工作区清单](Cargo.toml) 声明六个包。`island-ai` 与 `island-sim` 互不依赖，均不依赖终端。发布启动器独立，接入发布渠道时优先复用引擎 `umaai-launcher`。当前不引入更新库和虚构的分发地址。

## 现有入口

| 责任 | 位置 |
|---|---|
| 默认配置和覆盖层、加载与校验 | [config.rs](crates/island-core/src/config.rs)、[输入与选项](crates/island-core/src/config/inputs.rs)、[data.rs](crates/island-core/src/data.rs) |
| 设施升级、预算与评价增益 | [facility.rs](crates/island-core/src/data/facility.rs)、[planning.rs](crates/island-core/src/data/planning.rs)、[checkpoint.rs](crates/island-core/src/data/checkpoint.rs) |
| 计划校验、建设结算与评价时点 | [plan.rs](crates/island-core/src/game/construction/plan.rs)、[建设推进](crates/island-core/src/game/construction/mod.rs) |
| 人员、灵感标记与牵绊 | [roster.rs](crates/island-core/src/game/roster.rs) |
| 事件时点和账本 | [阶段结算](crates/island-core/src/game/events/mod.rs)、[已知事件](crates/island-core/src/game/events/known.rs)、[单笔效果](crates/island-core/src/game/events/effects.rs)、[塔克](crates/island-core/src/game/events/tucker.rs)及[观测](crates/island-core/src/game/events/tucker/observation.rs) |
| 灵感与属性换算 | [卡池](crates/island-core/src/data/hints.rs)、[领取与等级账本](crates/island-core/src/game/events/hints.rs)、[单层五维](crates/island-core/src/game/rewards.rs) |
| 训练资产、预览与结算 | [training.rs](crates/island-core/src/data/training.rs)、[行动结算](crates/island-core/src/game/training/mod.rs)、[支援效果](crates/island-core/src/game/training/support.rs)、[动态固有](crates/island-core/src/game/training/support/unique.rs)、[跨回合固有](crates/island-core/src/game/training/history.rs)、[数值计算](crates/island-core/src/game/training/numeric.rs) |
| 建局和只读快照 | [game/mod.rs](crates/island-core/src/game/mod.rs) |
| 阶段与动作 | [stage.rs](crates/island-core/src/game/stage.rs)、[action.rs](crates/island-core/src/game/action.rs) |
| 赛事和指令 | [赛历](crates/island-core/src/game/racing/calendar.rs)、[目标](crates/island-core/src/game/racing/goals.rs)、[报名与限期](crates/island-core/src/game/racing/mod.rs)、[行动准入](crates/island-core/src/game/commands.rs)、[赛果](crates/island-core/src/game/events/race.rs) |
| 引擎契约和分支 | [traits.rs](crates/island-core/src/game/traits.rs) |
| 通用帧到局面、在线输出 | [通用帧](crates/island-core/src/game/restore/mod.rs)、[离线核对](crates/island-core/src/game/restore/offline.rs)、[island-ai](crates/island-ai/src/lib.rs) |
| 样例训练员与 Race 搜索 | [trainer.rs](crates/island-core/src/trainer.rs)、[search.rs](crates/island-core/src/search.rs) |
| 终端、人工核对 | [main.rs](crates/island-cli/src/main.rs)、[manual.rs](crates/island-cli/src/manual.rs) |
| 连续实录核对 | [阶段及观测输入](crates/island-core/src/game/replay/continuous.rs)、[开局和独立对照](crates/island-core/src/game/replay/continuous/state.rs)、[命令行](crates/island-cli/src/recording.rs) |
| 二期建设清单对照 | [配对计算](crates/island-sim/src/bench.rs)、[命令行](crates/island-sim/src/bin/compare-plans.rs) |

## 建设阶段

`IslandData` 在加载时校验九张剧本专表，查询时用完整设施状态编号、卡组档位和期次。提交时将目标和各项累计费用一起锁定。结算只应用已达节点能覆盖的计划前缀。

[灵感池](data/hints.json)、[剧情元数据](data/observed_stories.json)、[两服赛历](data/race_calendar.json)和[目标](data/race_goals.json)内嵌在 `island-core` 并跨局共享。`target_races.json` 仅保留旧奖励档记录。卡组初始化确定塔克的实际槽位和建设预算。`build_game` 采用默认参数，宿主可通过 `configure` 应用剧本配置。`online` 仍只用样例训练员。

| 回合 | 阶段顺序 |
|---|---|
| T3 | Begin → Plan → Train → End |
| T12、24、36、48 | Begin → Train → End → CheckPoint → Review → Plan |
| T60 | Begin → Train → End → CheckPoint → Review |
| 其余 | Begin → Train → End |

- `Train` 是行动决策点，也承载 URA 比赛。普通行动结束时的节点由 `End` 结算。经典年合宿的节点延至 T41 的 `Begin`。T65 赠券、T73 清券也在 `Begin`。
- `settle_events(day, KnownEvents)` 按当前阶段处理已知结果。`Begin` 和 `End` 成功后各调用一次 `Game::next`。未提交时推进失败，`generate_events` 不另发事件，旧 `apply_event` 拒绝无阶段的事件输入。`record_turn` 只推进发展 Pt 与用券，不能作为前序比赛证据。
- 评价提交和奖励分开。第 2、4 期大好评提升普通训练等级并加入额外成员。T74、76、78 只允许 URA。参赛时记录待结算状态，收到合法赛果后才更新名次、获胜记录、粉丝及达标状态。
- 续跑须使用完整局面。只读快照不保存累计费用或待发奖励。只含通用段的在线帧没有建设状态，不能据此模拟后续回合。

## 决策点

计划枚举与提交校验共用剩余预算判定。已选计划按累计成本锁定。相同终态且顺序不同的计划保持独立。

行动和预览共用准入检查。固定赛和 URA 按服别、目标及实际分支筛选，核对报名粉丝门槛。用户设置的最低适性只限制自选赛。主页及可报清单仅限当日。已核实的自选清单和赛前粉丝是报名条件。赛程表负责候选，`RaceResult` 提供真实结算。未进入目标赛、赛果或限期失败时保留明确的失败原因。无建设状态的通用帧只能列底座候选。

## 训练与随机流

- `Begin` 处理延期建设、固定事件、塔克判定及其余普通剧情，最后生成面板。继承修改适性时重算已启用的合表和区间。实录替代本次塔克判定时，不消耗相应的模型抽签。
- `training_preview` 读取当前参训者、各层增益和上限。五项训练的引擎查询与手动面板复用同一条计算路径。计算支援效果时传卡组、资产、服别和参与者。卡片固有须分开换算，不能只用合并过的倍率。
- `settle_training` 可输入成败。成功先处理训练收益和同训牵绊。`End` 先查整批互斥，在赛事中按赛前剧情、首笔奖励、赛后剧情、发展 Pt、建设的顺序结算。训练灵感先于塔克重复事件。角色结局晚于剧本与塔克。
- `Begin`、`End`、`Review` 和塔克外出在副本上计算，成功后一次提交。事件抽签使用规则流中的事件流。阶段出错保留调用前局面及规则流，其他行动和外部决策流没有这项回滚保证。
- [连续回放](docs/p5-validation.md)只用开局实录初始化一次。回放层负责顺序和首差，局面检查当前人员与随机领取结果。每个事件阶段在副本中消耗当期灵感记录，缺失或剩余均拒绝提交。训练直接实结与回合末结果分别核对。
- [事件进度](crates/island-core/src/game/events/mod.rs)登记本回合的行动结果、已完成的 End 和跨回合剧情历史。换日清空当日行动，保留连续剧情、次数和固有等级。重复调用已完成的 End 安全返回，显式重交实录仍报错。
- [建设分项回放](crates/island-core/src/game/replay/reference.rs)、[训练分项回放](crates/island-core/src/game/replay/training.rs)、[事件回放](crates/island-core/src/game/events/known/tests.rs)和[赛果回放](crates/island-core/src/game/events/race/receipts.rs)分别恢复必要字段。[合成局夹具](crates/island-core/src/game/events/fixture.rs)只在测试中显式赋予其他机制所需的输入。

## 引擎与剧本约束

- 只有一套状态迁移。主循环和搜索从相同决策点执行同一动作，回合内剩余步骤只执行一次。在线还原提供已有状态，不能补发已经结算的奖励。
- `Stage` 无负载，`StageId` 显式编号且只增不改。保留 `Begin = 0`、`Train = 1`、`End = 2`，新增 `Plan = 3`、`CheckPoint = 4`、`Review = 5`。
- `Game`、`TrainingValueSource`、`FlatSearchGame` 的同一 trait 实现完整保留在一个文件。`BaseGame` 经 `Deref` 引用时避免与契约方法重名。
- 人头前缀与卡组逐槽对应，编组外成员追加。按卡和角色定位塔克，禁止根据第六槽或独立等级参数推定在场。
- 引擎维护回合固定流、事件流，局面维护策略流，训练员只用决策流。`fork_for_rollout` 负责克隆并注入分支种子。搜索过程不得读取实际未来，候选用相同的模拟场景配对。
- `IslandView` 只提供剧本自持、无副作用的值快照。通用状态由引擎提供，显示文本归宿主。前端和实验工具都不维护第二套规则。
- 尚无截断叶估值。自动跑局与搜索没有通用事件输入，不能直接推演未知未来。搜索分支按严格模式传播失败，不把缺记录当成有效样本。S7 暂缓。

进一步参考[引擎接入指南](umaai_next/docs/scenario/README.md)和[契约](umaai_next/docs/scenario/contracts.md)。
