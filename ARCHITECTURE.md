# 无人岛架构

`umaai-island` 是独立 workspace，`umaai_next/` 是固定版本的 Git 子模块。引擎负责通用计算，岛上设施、计划与阶段属于本仓。接入原则见 [ADR-0001](docs/adr/已采纳/0001-已采纳-独立剧本仓与引擎边界.md)。

## 当前依赖

```text
island-cli ──┬── island-ai ── island-core ── umaai / umasim / umaai-core
             ├── island-core
             └── umaai-cli / umaai / umasim / umaai-core

island-sim ──┬── island-core
             └── umaai / umasim / umaai-core
island-tools ┬── island-core
             └── umaai / umasim / umaai-core
island-launcher ── 子进程 → island online
```

[工作区清单](Cargo.toml) 声明六个包。`island-ai` 与 `island-sim` 互不依赖，均不依赖终端。发布启动器独立，接入发布渠道时优先复用引擎 `umaai-launcher`。当前不引入更新库和虚构的分发地址。

## 现有入口

| 责任 | 位置 |
|---|---|
| 默认配置和覆盖层、加载与校验 | [config.rs](crates/island-core/src/config.rs)、[输入与选项](crates/island-core/src/config/inputs.rs)、[data.rs](crates/island-core/src/data.rs) |
| 设施升级、预算与评价增益 | [facility.rs](crates/island-core/src/data/facility.rs)、[planning.rs](crates/island-core/src/data/planning.rs)、[checkpoint.rs](crates/island-core/src/data/checkpoint.rs) |
| 计划校验、建设结算与评价时点 | [plan.rs](crates/island-core/src/game/construction/plan.rs)、[建设推进](crates/island-core/src/game/construction/mod.rs) |
| 人员、灵感标记与牵绊 | [roster.rs](crates/island-core/src/game/roster.rs) |
| 事件生成与结算 | [通用事件](crates/island-core/src/game/events/effects.rs)、[角色状态与失败率偏移](crates/island-core/src/game/rewards/status.rs)、[行动与结局](crates/island-core/src/game/events/mod.rs)、[塔克](crates/island-core/src/game/events/tucker.rs) |
| 灵感与属性换算 | [卡池](crates/island-core/src/data/hints.rs)、[领取与等级账本](crates/island-core/src/game/events/hints.rs)、[单层五维](crates/island-core/src/game/rewards/mod.rs) |
| 支援卡等级与固有解锁 | [两服词条](data/card_effects.json)、[逐级求值](crates/island-core/src/data/cards.rs)、[卡组等级与切服](crates/island-core/src/game/mod.rs) |
| 训练资产、预览与结算 | [training.rs](crates/island-core/src/data/training.rs)、[行动结算](crates/island-core/src/game/training/mod.rs)、[支援效果](crates/island-core/src/game/training/support.rs)、[动态固有](crates/island-core/src/game/training/support/unique.rs)、[跨回合固有](crates/island-core/src/game/training/history.rs)、[数值计算](crates/island-core/src/game/training/numeric.rs) |
| 建局和只读快照 | [game/mod.rs](crates/island-core/src/game/mod.rs) |
| 阶段与动作 | [stage.rs](crates/island-core/src/game/stage.rs)、[action.rs](crates/island-core/src/game/action.rs) |
| 赛事和指令 | [赛历](crates/island-core/src/game/racing/calendar.rs)、[目标](crates/island-core/src/game/racing/goals.rs)、[报名与限期](crates/island-core/src/game/racing/mod.rs)、[行动准入](crates/island-core/src/game/commands.rs)、[赛果](crates/island-core/src/game/events/race.rs) |
| Game 与 TrainingValueSource 契约 | [traits.rs](crates/island-core/src/game/traits.rs) |
| 台服在线还原与面板双检 | [完整局面](crates/island-core/src/game/restore/online.rs)、[训练校验](crates/island-core/src/game/restore/panels.rs)、[建设](crates/island-core/src/game/construction/restore.rs)、[赛历](crates/island-core/src/game/racing/online.rs) |
| 常驻进程与决策响应 | [island-bridge](crates/island-cli/src/bridge/main.rs)、[共用决策](crates/island-cli/src/bridge/decide.rs)、[进程边界](docs/adr/已采纳/0005-已采纳-台服在线决策采用独立常驻进程.md) |
| URA 小黑板 | [本地启动器](crates/island-launcher/src/main.rs)、[在线入口](crates/island-cli/src/online.rs)、[局包排序](crates/island-cli/src/online/archive.rs)、[插件帧适配](crates/island-ai/src/pioneer.rs)、[职责划分](docs/adr/已采纳/0006-已采纳-小黑板与桥接进程共用单次决策.md) |
| 在线事件与实选追踪 | [事件还原](crates/island-core/src/game/restore/event.rs)、[逐按钮估值](crates/island-core/src/value/online.rs)、[事件建议](crates/island-cli/src/bridge/decide/event.rs)、[配对复评](crates/island-core/src/search/review.rs)、[运气统计](crates/island-cli/src/luck.rs)、[决策边界](docs/adr/已采纳/0007-已采纳-在线待选事件独立搜索与实选追踪.md) |
| 只读估值和基策 | [value](crates/island-core/src/value/mod.rs)、[资源](crates/island-core/src/value/resources.rs)、[事件](crates/island-core/src/value/events.rs)、[trainer.rs](crates/island-core/src/trainer.rs) |
| RACE、终局统计、搜索契约与 D-ARC | [search.rs](crates/island-core/src/search.rs)、[search/game.rs](crates/island-core/src/search/game.rs)、[search/luck.rs](crates/island-core/src/search/luck.rs) |
| 终端、人工核对 | [main.rs](crates/island-cli/src/main.rs)、[manual.rs](crates/island-cli/src/manual.rs)、[在线回合面板](crates/island-cli/src/online/board.rs)、[搜索结果与终端输出](crates/island-cli/src/online/display.rs) |
| 整局集成测试 | [默认、无塔克、指定和轮换卡组](crates/island-core/tests/forward.rs) |
| 多卡组基准和配对 | [bench](crates/island-tools/src/bench.rs)、[统计](crates/island-tools/src/report.rs)、[归档规则](benchmark/README.md) |
| [性能剖面](docs/perf_profiling.md) | [固定根](crates/island-tools/src/profile/mod.rs)、[阶段计时](crates/island-tools/src/profile/stages.rs)、[根搜索](crates/island-tools/src/profile/root.rs)、[搜索观测](crates/island-core/src/search/observation.rs)、[分配计数](crates/island-tools/src/profile/allocs.rs) |
| 只读实录校验 | [协议](docs/capture_schema.md)、[audit-capture](crates/island-tools/src/audit.rs)、[面板复算](crates/island-core/src/game/training/panel.rs) |
| 二期建设清单对照 | [配对计算](crates/island-sim/src/bench.rs)、[命令行](crates/island-sim/src/bin/compare-plans.rs) |

## 估值与搜索

[ADR-0003](docs/adr/已采纳/0003-已采纳-建设计划等价剪枝与全程搜索.md) 规定核心模块的单向依赖。箭头指向被依赖方。

```text
game    → data, config
value   → game
trainer → value, game
search  → trainer, value, game
```

- `game` 提供不含资产引用的 `Copy` 快照 `EvalState`。建设两节点的设施状态及余额由 `plan_preview` 计算，评价溢出回复由 `review_recovery` 查询。预览、估值和基策均只读，不消耗随机数。
- [训练计算](crates/island-core/src/game/training/mod.rs)在游戏层生成内部结果 `Training`。成功分支记录五维原值与技能 Pt 增量、体力变化和发展 Pt，失败分支记录失败率与失败时的体力变化。[估值](crates/island-core/src/value/mod.rs)按概率加权，行动结算只应用实际分支。公开的 `IslandGame::training_preview` 先检查准入，再从同一计算结果换算上下层展示值并收集灵感槽位。
- `IslandValue` 以评分为单位估计局面、动作和事件选项。结合五维边际、技能 Pt、灵感、体力、干劲、牵绊、失败风险、设施、发展 Pt 和岛训券。非递归的 `IslandTrainer` 比较合法候选，平分保留原顺序。T65–72 的库存估值与基策共用截至 T72 的后续非目标赛日数。若余券超过该天数且能用券，基策直接选岛训练。
- 主局在 `Plan` 按前半与满额节点的两组六项设施状态生成等价代表，保留路线差异。只对推演分支在 `fork_for_rollout` 时开启 `rollout_fast_plan`，后续规划由 `BuildPlan::greedy` 直接构造一份代表，不走 DFS。[规划偏好](crates/island-core/src/config/policy.rs)由五维权重、卡组各擅长人数、熟练路线权重和海之家升级倍率构成，供游戏层和估值层共用。灵感权重只用于训练、事件和局面的灵感折算。贪心在六槽内按设施增益除以（100 + 升级费用）选取可负担的边，最后还原两节点的等价代表。根动作与主局都调用 `apply_decision`。
- `IslandSearchTrainer` 在整局的多候选行动和规划点执行并行、严格的 RACE，单候选直取，推演中的事件交给基策。仅当规划候选超过 K 时，先按估值保留至多 2K，再用小预算 RACE 按均值保留 K 个，恢复原序后精搜并映射回原下标。[默认配置](data/island_config.toml)取 K=24，每个候选粗筛预算 16 次、精搜预算 1024 次。CLI 预算为零时直接跑基策。
- 末期用券与 D-ARC 门控均调用 `game.projected_goal_race`，以从 1 开始的游戏回合查询当前日至 T78 的目标赛和 URA。条件目标默认取同序号最早未跳过的日期，完成后不重复。
- 无人岛搜索读取 `island_config.toml`。`ai_config.toml` 的通用搜索预算与剧本默认值保持一致，技能 Pt 偏好默认为 1.0。D-ARC 默认关闭，CLI 的 `--darc` 和 `--no-darc` 互斥。显式启用后仅在精搜参与风险重排，`Stage::Plan` 风险预算固定为零，仍保留多候选决策的独立复评。引擎首轮采样后，用本局 `umasim::luck::LuckTracker` 的副本和本轮观测计算风险上下文，冻结到 `RacePrimed::finish`，首轮波动优先取精搜子集中基策所选动作的官方评分标准差，终轮取中选动作。
- 离线自博弈开启 D-ARC 时只复评中选动作。将下标映射回原动作表，从精搜后决策流的副本按回合及原下标派生独立流，均匀采样 `min(256, search_n)` 次。门控和局限见[近似清单](docs/stubs.md)。
- 桥接 v1 与小黑板的单次搜索均不读取跨帧运气历史，关闭 D-ARC 风险重排和自博弈复评。小黑板另为多候选行动和建设规划保存[配对复评](crates/island-core/src/search/review.rs)。统计基策从完整合法候选中选取，配对流按主种子、零基回合与决策面独立派生，主搜索种子不变。每侧取 `floor(min(256, search_n) / 2)` 个场景。先计算基策均分，下一次有效观测只确认实选，规划按旧局面的等价代表匹配。与基策同选时复用均分，即使基策未进精搜也可结算运气和操作收益。漏掉规划或无法确认中间行动为强制赛时跳过该段。粗筛本身、事件、强制单选和预算不足两次的决策均不产生运气观测。
- `FlatSearchGame` 完整实现在 `search/game.rs`。推演到终局，`max_depth = 0`。生涯失败的搜索分固定为 −50,000，正常局仅对已折算的 Pt 分量乘一次 `search.pt_favor_rate`，省略时继承 `trainer.pt_favor_rate`，默认 1.0。`IslandTerminal` 独立记录五维原值、`total_pt()`、失败标志和官方评分。CLI 的技能 Pt 列显示 `skill_pt`。

## 建设阶段

`IslandData` 在加载时校验九张剧本专表，查询时用完整设施状态编号、卡组档位和期次。提交时将目标和各项累计费用一起锁定。结算只应用已达节点能覆盖的计划前缀。

[两服词条](data/card_effects.json)提供训练、赛后与粉丝加成及固有解锁等级。`IslandGame` 建局时按当前突破档满级解析卡组，`set_card_levels` 和切服会重新解析。训练和赛奖复用这份结果。

[灵感池](data/hints.json)、[两服赛历](data/race_calendar.json)和[目标](data/race_goals.json)由剧本维护。`Construction::from_deck` 按卡组返回建设状态与可选的塔克卡号与突破档组合值。无塔克取 `deck_id = 0`，跳过塔克的临时效果、事件、外出与链接奖励。

[ADR-0002](docs/adr/已采纳/0002-已采纳-通用前向模拟.md)规定主循环和搜索共用前向模拟。`IslandGame::newgame` 默认日服，`Runner::run_game` 负责注入规则主种子并推进。手动驱动先调 `set_rule_master`，再交替调用 `Game::run_stage` 和 `Game::next`。

| 回合 | 阶段顺序 |
|---|---|
| T3 | Begin → Plan → Train → End |
| T12、24、36、48 | Begin → Train → End → CheckPoint → Review → Plan |
| T60 | Begin → Train → End → CheckPoint → Review |
| 其余 | Begin → Train → End |

- `Train` 是行动决策点，也承载 URA 比赛。普通行动结束时的节点由 `End` 结算。经典年合宿的节点延至 T41 的 `Begin`。T65 赠券、T73 清券也在 `Begin`。
- `CheckPoint` 提交评价并切换预算，`Review` 发放回复、奖励与灵感。第 2、4 期大好评提升普通训练等级并加入额外 PJ。T74、76、78 只允许 URA。
- 续跑须使用完整局面。只读快照不保存累计费用或待发奖励。`island online` 从插件的 `pioneer` 段读取局内事实，`island-bridge` 从宿主请求读取。两者共用行动和规划的还原及搜索，不补发历史奖励。小黑板另支持当前待选事件。仅有通用帧时无法提供实战建议。

## 决策与事件顺序

小黑板会话保存[最近一次决策](crates/island-cli/src/bridge/decide/reuse.rs)。每帧先还原并校验，再比较局号、种子、剧本配置、完整局面和有序候选。主页指令按准入集合比较。事件根还核对事件实例、按钮编号和按顺序结算的奖励与权重。游戏层提供结构化的奖励与实收增量，[小黑板](crates/island-cli/src/bridge/decide/event/labels.rs)负责显示名称和格式。相同条件下复用候选统计，按当前帧生成响应。实机复核通过才发布建议和更新运气。桥接进程没有此会话状态。

[决策时点](crates/island-core/src/game/stage.rs)按建设窗口确定行动与规划的顺序。中间有未观测的规划或缺少强制比赛证据时，运气结算断开。条件赛须同时核对当日已确认的强制节目、实选指令和赛果。为支持同位置更正实选，运气会话保留当前观测、前一个有效决策的观测和最近一段结算前的统计快照。复评按候选缓存独立样本，后继帧只能确认实选，不能改变复评局面或随机流。

[ADR-0007](docs/adr/已采纳/0007-已采纳-在线待选事件独立搜索与实选追踪.md)约定在线事件的决策边界。行动前的事件在当前站位上接续本日行动，行动后的事件只处理尚未结算的后续阶段。每个按钮的多个结果保留为同一组。按[事件权重规则](docs/adr/已采纳/0008-已采纳-在线事件成败分支的缺省权重.md)，明确的两支成败结果缺少权重时使用默认成功率，不能识别的多结果保留区间比较。下列顺序描述主局与推演内部的推进。

1. `Begin` 先处理塔克 T+1 效果和建设，再生成站位、灵感和海之家面板。海之家每次固定预取五个 `next_u64` 随机字，同类超额时用 `bucket_of` 采样，避免打乱共同随机数配对。
2. `generate_events` 优先取固定事件和符合条件的 T25 塔克新年。固定事件、合宿或 `no_event_turns` 抑制随机部分。其余回合先判塔克解锁，再按 [constants.json](data/constants.json) 的分布和 [events.json](data/events.json) 的事件数据抽取支援卡连续剧情、育成马事件、掉干劲或空事件。
3. `Game::run_event` 通过 `Trainer::select_event_choice` 选择事件选项，`apply_event` 复用 `BaseGame::apply_base_event`，再更新状态、牵绊与塔克进度。4012、4013 追加继承收益和上限，刷新适性筛选。
4. `Plan` 枚举与提交共用预算判定，仅候选生成折叠等价顺序，合法有序计划仍可提交。`Train` 的预览与行动共用准入。只有目标日才检查错过目标。自选赛保留建局时传入的 `race_grades`，每次按原表限档与当前场地、距离适性取交集，再按已知粉丝与可选报名清单筛选，赛奖走 `BaseGame::push_race_event`。
5. `End` 处理行动结果、建设、训练灵感和塔克同训事件，再处理当日固定奖励与限期，最后消费 `base.unresolved_events`。`Begin`、`End`、`Review` 就地推进，不保证出错后整局回滚。
6. `Game::next` 在生涯失败或正常终局时停止。`on_simulation_end` 接受生涯失败或已结算的 T78，失败局不补发结局。其他中途停局报错。

## 离线工具

- `bench --server jp|tw` 选择服别，默认日服。`--decks` 指定卡组文件，默认读取 `benchmark/decks.json`。台服与实录校验共用建局后的切服流程。

- `bench` 通过 `std::thread::scope` 在每档内并发跑局，各局用同一个种子值分别初始化规则流与决策流，按种子排序后汇总。搜索默认一次跑一局，保留局内并行。`compare` 校验档位、衣装与有序卡组后按种子逐局相减，`--common-seeds` 在每档内取交集。
- 普通 `bench` 只计整局墙钟。[阶段推进](crates/island-core/src/game/traits.rs)用空观察者执行 `stage_body`，`profile-stages` 用[计时观察者](crates/island-core/src/game/stage.rs)调用同一实现。阶段内训练员借用候选切片，公开的 `Game::list_actions` 返回自有列表。
- `profile-root` 沿基策推进，按游戏回合和阶段同时定位决策根，在原动作表上重置决策流并重放选择。`bench --search-stats` 沿整局搜索轨迹按局汇总。两者按需启用 RACE 探针，均要求关闭 D-ARC。
- 仅在 [island-tools](crates/island-tools/Cargo.toml) 启用 `profile-allocs` 特性时安装全进程计数分配器。该构建的所有子命令都承担计数开销。普通版计时与分配检查分开运行，见[复现说明](docs/perf_profiling.md)。
- `audit-capture` 按服别和可选的局级 `card_levels` 建局，台服先调用 `use_taiwan_training()`。`panel_preview` 在临时副本上读取行动前条件，复用训练计算。`race_fans_preview` 复用报名时的名次与粉丝估算，跳过资格检查。实测与预测只在统计时比较，不推进主局。

## 引擎与剧本约束

- 只有一套状态迁移。主循环和搜索从相同决策点执行同一动作，回合内剩余步骤只执行一次。在线还原提供已有状态，不能补发已经结算的奖励。
- `Stage` 无负载，`StageId` 显式编号且只增不改。保留 `Begin = 0`、`Train = 1`、`End = 2`，新增 `Plan = 3`、`CheckPoint = 4`、`Review = 5`。
- `Game`、`TrainingValueSource`、`FlatSearchGame` 的同一 trait 实现完整保留在一个文件。`BaseGame` 经 `Deref` 引用时避免与契约方法重名。
- 人头前缀与卡组逐槽对应，编组外成员追加。按卡和角色定位塔克，禁止根据第六槽或独立等级参数推定在场。
- 引擎维护回合固定流、事件流，局面维护策略流，训练员只用决策流。`fork_for_rollout` 负责克隆并注入分支种子。搜索过程不得读取实际未来，候选用相同的模拟场景配对。
- `IslandView` 只提供剧本自持、无副作用的值快照。通用状态由引擎提供，显示文本归宿主。前端和实验工具都不维护第二套规则。
- `FlatSearchGame::apply_root_action` 与主局共用动作实现。粗筛、精搜均使用 `with_strict_rollout(true)`，推演错误向上传递。

进一步参考[引擎接入指南](umaai_next/docs/scenario/README.md)和[契约](umaai_next/docs/scenario/contracts.md)。
