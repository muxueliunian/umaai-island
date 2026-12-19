# umaapi 与无人岛在线决策 v1 核对单

2026-12-20。进程边界见 [ADR-0005](adr/已采纳/0005-已采纳-台服在线决策采用独立常驻进程.md)。本页保留实施前的核对记录。双方已确认调整，最终线格式和进程实测见 [island-bridge v1](umaapi-bridge.md)。

## 哪些帧可以决策

| 节点 | 输入时点 | 对已结算状态的处理 |
|---|---|---|
| T3 规划 | `playing_state=35`，首期计划提交前 | 当日人员已落位，建议传六格站位、灵感和主页约束。提交后直接进入同日行动 |
| T12、24、36、48 规划 | 上期行动和评价奖励均已结算，下一期尚未提交 | 传下一期预算、零发展 Pt、空计划和全部已生效评价。当日赛果可以已在历史内。无需站位与灵感 |
| T1–78 行动 | `playing_state=1`，行动前且无待处理事件 | 本回合的实际行动和赛果均不得出现在输入中。按天清除主页与报名限制 |

[阶段转换](../crates/island-core/src/game/stage.rs)中首期规划和续期规划的下一步不同。六局提交前的 30 个规划帧均满足上表。六次 T3 提交前后的卡槽、PJ 人数和灵感一致。后四期直接使用提交后的回包会读到下一天。

## 请求字段建议

### 面板与卡组

- `turn` 一基。仅在还原时减一。五维和上限以 `displayed` 传输，内部取 `d + max(0, d - 1200)`。展示增量直接对比两层预览之和，体力取未按上限截断的有符号增量。
- 六张卡按编组顺序传卡号、突破和实际等级。先切台服，再设置等级。示例中的 301374 是团体卡，`group_buff_active:null` 应报 `incomplete_state`。有已解锁的 106 型友情固有时，未知 `friend_counts` 同样拦截。
- 仅按最终准入的训练指令集合核对面板。每项恰好一次，禁止用 `verify_panels:false` 绕过。预览与期望不符时返回 `panel_mismatch` 和逐字段差异，不调用搜索器。示例启用了六个训练却仅列一项，不能作为成功测试。强制目标赛日若只有 3101 假亮，应传空面板。
- `training_levels` 取当日有效等级。建议 `train_click_counts` 定义为非合宿普通五训各自的成功次数，不包含失败和岛训练。`training_exec_info_array` 包含合宿训练，不能直接代用。六局按实际成功回执独立累计，加上第 2、4 期大好评升级，和普通训练等级逐帧相符。合宿可另传 `ordinary_levels`，取 `training_level_info_array` 的普通指令等级。
- 六格 `seats` 不计工作人员和无塔克时的场景 NPC 113。建议另传 `noncard_positions`，分别指定理事长、记者的五训槽位或缺席。`pj_total` 取 `evaluation_info_array` 中编组外的 PJ 总数。未编入塔克的一局 T3 为 5 人，其他五局为 6 人。席位人数之和不能代表总名册。
- `chara_effects` 保留全部原始 ID。状态 6 同时影响疾病和练习失误，10、11 影响练习修正。另建议传 `skill_tips_array` 的组号、稀有度与等级，区分已学技能计数与灵感账本。未知持续时间和暂未模拟的效果需单列告警或拒绝。

依据为[面板输入](../crates/island-core/src/game/training/panel.rs)、[训练结算](../crates/island-core/src/game/training/mod.rs)、[人员分配](../crates/island-core/src/game/roster.rs)、[灵感账本](../crates/island-core/src/game/events/hints.rs)。

### 设施与岛训券

- 期初设施由当前设施和完整 `active_plan[].prev_state_id` 还原。按连续优先级编译锁定计划并复核累计定价。已建成项仍应在锁定计划中。
- `gain_shima_training_pt_array` 是两条门槛。行动前按实有发展 Pt 取已结算线，T37–40 延期取零，T41 在全部建设事件完成后取值。可传 `settled` 交叉校验。按已结算线推导的设施必须和实录一致，禁止重放节点奖励。六局有锁定计划的行动帧按此复算设施均匹配。
- T1–2 一期尚无计划。T61 起 `period=null`、预算和发展 Pt 为零、计划为空、门槛为 `[0,0]`。T65 已包括离开合宿时的赠券，T73 起券为零。两段夏合宿期间记录显示的零不能覆盖进场前库存。
- `legal_upgrades` 建议为当前六设施的完整直接边集合，按四字段进行集合比较，拒绝遗漏、重复和价差。样例 `10110 → 10120` 的实际费用为 100。第二批第一局 T12 实际顺序为 `10620 → 10120 → 10220`，合计 300 + 100 + 100 = 500。若只选前两项，余下 100 足以支付 102 的全部可选路线，需继续选择。
- 继续使用现行 `PlanOptions::required_slot`。若每个未选设施都至少有一条路线付不起，允许余款。台服客户端判断依据由宿主方提供，本次未另行核验二进制。

依据为[主表](../data/island.json#L281)、[建设时点](../crates/island-core/src/game/construction/mod.rs)、[有序计划与余款](../crates/island-core/src/game/construction/plan.rs#L233)。

### 塔克与赛事

- 无塔克传 `tucker:null`。编入时 `card_slot` 为零基。建议 `stage` 依次为 0 未初遇、1 已遇未解锁、2 已解锁、3 离场。外出已用 0–5 段。`events_seen` 同时保留事件号和剧情号，多选分支从 1 开始，实录无选择的 0 只表示无分支。历史只登记，不再次发奖。
- 建议 `tucker.active`、`tucker.next` 分别表示当日及下一日。各含 `shared:[u8;6]` 按卡槽记录同训固有百分数和 `event:u8` 记录全体普通卡的事件百分数。依据回包 `gain_partner_support_effect_array` 中类型 19 的来源和目标区分，两种加成不得先行相加。已知无效果显式传零，未知不按零处理。
- `race_aptitudes` 与引擎同为 G=1 到 S=8。顺序分别为草、泥，短、英、中、长，逃、先、差、追。自选赛最低适性缺省取配置，当前为 B=6。
- `route_id` 取台服 `single_mode_route.id`。衣装 100901 的路线是 3。六局的 108802、104101、102902 分别对应 88、21、63。现有目标表按衣装映射角色，严格校验路线号需要补台服映射。
- 建议 `goal_due` 保留 `route_race_id,turn,race_type,condition_type,condition_id,condition_value_1`，有实际目标赛时补 `program_id`。无当日目标传 null。URA 的 10001–10003 是比赛组号，实际节目须在 `available_races` 与本地当日目标交集中唯一确定。普通自选赛先和本地可选赛历取交集，再按准入规则筛选。服务端清单可能包含非自选赛。
- 历史按最终结算赛果传入，续关去重。`race_history[].fans_gained` 建议可省。记录中的赛果数组没有该字段。仅用 `state.fans` 还原当前累计值。
- `correlation` 完整回显，校验回合和阶段与请求一致。宿主保证同局序号、执行幂等和过期响应丢弃。进程无跨请求顺序记忆。

依据为[塔克临时效果](../crates/island-core/src/game/events/tucker.rs)、[赛事准入与分支](../crates/island-core/src/game/racing/mod.rs)、[目标表导出](../scripts/export_race_goals.py)。

### 未知值与决策

| 输入 | 建议处置 |
|---|---|
| T4–72 库存未知、相关卡组缺团体状态或友情层数、关键目标分支或塔克待生效加成未知 | 拒绝搜索。T1–3 与 T73 起库存只能为零 |
| 夏合宿缺普通成功数及普通等级 | 拒绝搜索。仅有合宿等级 5 无法反推常态 |
| 非合宿缺普通训练成功次数 | 由有效等级扣除评价影响，保留可证下界，余数按 0 并告警 |
| 蓝星未知、额外继承未知 | 蓝星按零，额外继承取配置，分别告警 |
| 单张团体卡激活但剩余时长未知 | 仅根回合激活并告警，多团体独立状态无法用单个布尔量表达 |
| 单候选、零预算 | 分别使用 `forced_single`、`baseline`，采样数为零，搜索均分为空 |
| 多候选且预算为正 | 复用实际搜索结果，样本数按各候选真实采样次数返回。D-ARC 不在请求间累积历史 |

## 可复现的输入基线

数据来自本机 `umaapi/umaclient/logs/agent/` 下的首局 `pioneer-20261219-062202.enriched.turns.jsonl` 和两批 `pioneer-probe*/results/run-*.turns.jsonl`。只使用已记录的离线副本。回放应取每次行动或规划的前一条稳定盘面。不能用实际选择、后续赛果或结局反推当前搜索的未知事实。

| 样本 | 行动 | 规划 | 无五训 | 可核对训练面板 | 现有离线面板差异 |
|---|---:|---:|---:|---:|---:|
| 首局 | 78 | 5 | 13 | 337 | 0 |
| 第一批两局 | 156 | 10 | 26 | 745 | 0 |
| 第二批三局 | 234 | 15 | 41 | 1042 | 0 |
| 合计 | 468 | 30 | 80 | 2124 | 0 |

80 个无五训节点中有 34 个 3101 假亮，T31 有 4 个。18 个 URA 比赛日均有唯一实际节目。六局共 95 场赛果，按实际卡级复算新增粉丝平均绝对误差为 1920.33，最大 24645。六局未证明所有条件目标、团体卡、R 塔克和未知历史都可续搜。

本机用 `umaapi/tools/agent_driver/export_island.py` 和同服主表重新导出实际等级，在岛仓运行现有 Release 工具。旧版 `.capture.jsonl` 不含实际卡级，不能直接用于未满级验收。

```powershell
./target/release/island-tools.exe audit-capture --input logs/umaapi-preflight-20261220-052551
./target/release/island-tools.exe audit-capture --input crates/island-tools/tests/captures_2c
```

[仓内节选](../crates/island-tools/tests/captures_2c/) 11 个行动日逐字段对应六局中的 11 天，含 58 个可验证面板和一个仅赛果帧。节选没有完整计划和目标历史。应按原局与回合补齐，不能重复累计覆盖数。上表未运行桥接决策，仍需验证双检拦截、实际搜索、错误恢复、幂等性、规划输出和进程性能。
