# P6、P7 与 S8 对照及决策

> 历史记录。以下接口、命令与结果对应当时版本。当前请查[前向验收](tests_overview.md)与[近似清单](stubs.md)。

2026-12-18 · 本轮 A–G 已获同意，区别于 S6 选项。下文保留调研时的证据和取舍。实验显式建局，P5 严格回放保留。G 只做离线核对。当前验收状态见[交接](handoff.md)。

## 本轮决策

| 编号 | 建议首版 | 可选范围或代价 |
|---|---|---|
| A · 输入边界 | 严格回放继续缺项报错。单独显式启用的实验模式只生成已批准的输入，两种来源共用结算 | 不启用近似时仍可验算实录，不能跑未知未来。禁止把当前局真实未来当作分支输入 |
| B · 固定剧情与继承 | 先覆盖台服 102902 与[实录六卡](run-2026-12-17.md)。按角色、时期和选项建表。T31、55 使用局前单独指定的继承情景 | 大祭或 umasim 的因子公式可另作近似。未知多结果权重先保留为缺口，不能由看到某个选项推定其成功率 |
| C · 随机剧情 | 对允许发生的普通剧情尝试使用岛端权重 35/25/10/30。支援命中后试验连锁、普通、塔克独立、来宾 21/6/2/5。按卡槽推进并用两服主表限制候选 | 可把大祭的 31/25/10/34 作为对照。固定剧情、塔克解锁和剧本必发事件各自判定，不能整回合互斥 |
| D · 恢复与加练 | 普通休息、普通外出采用下表 umasim 分布。加练仅在成功普通五训后以 15% 提供选择。重伤额外两维等概率无放回，可含本项 | 若要抓娃娃可改用引擎普通外出模型。未批准前不额外抽取。保留既定的非智失败率 ≥30% 重伤 |
| E · 赛程与赛果 | 首版实验只在确认有资格的台服 102902 固定目标及 URA 上，按最终获胜、无重试作条件对照。保留 P4 的资格、粉丝、限期、晋级和失败处理 | 继续只用已知名次时无法独立跑完未知赛程。条件胜利的输出不能用于估计实机胜率，未明分支或自选资格不自动放行 |
| F · 赛奖与粉丝 | 台服用分级基础奖励和卡组倍率。按名次粉丝基数 ×（1 + 卡组粉丝加成）× 1.00 或 1.11，最终截整，分别报告资格判定 | 两种情景均为敏感性试验。日服出道、真实粉丝取整、倍率分布、URA 平票选道待核，不作通用规则 |
| G · 在线适配 | 先用 12 月实录离线核对写出和还原，再单独授权扩展现有 SendGameStatusPlugin。缺历史时只显示可核对的字段 | 可以只做离线转换，暂不动外部仓。实机连接、安装插件和开放策略需另行安排 |

现有 [P3、P4 录入契约](simulator-validation.md)和 [P5 连续验算](p5-validation.md)不依赖上述选型。后续至少区分正常 T78、实际育成失败、系统缺记录三种结束原因。育成失败保留在分母，缺记录不得按当前属性打终局分。[岛端 next](../crates/island-core/src/game/traits.rs) 在几种情况下都返回假，[引擎续跑](../umaai_next/crates/umasim/src/search/flat_search.rs)随后会进入终局处理。

## 分析器参考清单

用户指定只将实包可核实的剧情效果接入实验。下列本机分析器资料均不作执行输入。三份事件表虽能查到最初 27 个缺口的编号，男女表的效果字段同源，不能作为独立互证。源码见同级 UmamusumeResponseAnalyzer 的 `Database.cs` 和 `Entities/Story.cs`。

| 剧情 | 分析器线索 | 实包与处理 |
|---|---|---|
| 501029101、102 | 根性 +10、全属性 +5 | 台服预览为 +25、+8，以预览为准 |
| 501029800 | 体力 +15、干劲 +1 | 台服预览回体 25，实得 21 至封顶，不采用表内数值 |
| 830260001 | 体力 +10、牵绊 +5、干劲 +1 | T30 只核实体力 65→75，另两项封顶。首段缺失时后两段也不能跳发 |
| 501029517、519 和 830062001 | 降干劲、根性损失、技能提示等线索 | 等台服预览或未封顶的结算，不能把漏记的牵绊当零 |
| 501029300、301 | 合宿结束的随机三项与均摊向量互有差异 | 不用均摊值替代真实选中的三项 |
| 501029523、302 | 干劲升幅与抽签分支互有冲突 | T16 封顶移出模板。T49 只收录本次实包净回体 20，实验 result=1 是本仓编号 |

剧情表当前 63 条中 35 条有模板，28 条保留缺口。21 条来自选项预览，14 条来自单笔实结。以普通剧情首次可抽、尚无已触发记录、各选择都已提供为条件，缺模板概率约 23.87%。计入 30044 首段牵绊未满时的缺口，约为 28.19%。这是配置与候选集的推算，含空事件，不能当作游戏实测或整局中断率。

## P6 事件来源

### 取样与时点

11 月日服短局、台服短局与 12 月台服完整局分别读取。主表使用[日服 11 月 23 日、台服 11 月 21 日归档](client-evidence.md)，无法证明和每场服务端版本相同。先用待处理事件的 `event_id` 定位 `get_choice_reward`，再按 `check_event` 请求的 `current_turn`、`event_id` 和 `choice_number` 配对响应。三局各有 7、15、29 份选项预览，合计 41 个不同剧情、112 个出现过的选项和 130 行候选结果。预览有未选分支，无法据此推出各分支概率。现有元数据只校验身份、时点和选项数。

- 台服 102902 的 T25 `501029101` 预览为根性 +25、体力 +20、技能 Pt +20。[通用事件表](../data/events.json)的 4009 首项却是速度。T40 `501029104` 可选力量或根性 +10，T49 `501029102` 可选体力 +30、五维各 +8、技能 Pt +35。T49 的抽签 `501029302` 另在训练及塔克事件之后。
- [完整轨迹](../tests/fixtures/continuous/dec17.json)在 T2 就有 30263 首段，T13 有角色事件，T16 同时出现 7000 与 30263 第二段，T41 先结算延期建设再发第三段。T60 仍有 30260 第三段，T71 有卡组外事件。大祭 `crates/matsuri-core/src/game/event.rs` 第 93–214 行会在固定事件非空时直接返回，且其 `data/constants.json` 比岛端多屏蔽 T2、3、13。[umasim 事件队列](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationEvents.kt#L66-L144)在部分偶数回合派发。这两种时间表都不能照搬。
- 大祭 `game/traits.rs` 第 263–288 行使用蓝因子 ×6 加额外属性，倍率取 1。[引擎因子](../umaai_next/crates/umasim/src/game/inherit.rs)上限按蓝星数 ×5.33 截整。[umasim 无人岛](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoScenarioEvents.kt#L14-L39)继承 [基础事件](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/ScenarioEvents.kt#L40-L113)，按单枚 1/2/3 星给 5/12/21。两者均不能提供本局继承的全部上限、适性和逐组提示。

### 随机剧情与支援阶段

[岛端通用资产](../data/constants.json)的支援、角色、降干劲和剩余空事件依次为 35%、25%、10%、30%。大祭分别为 31%、25%、10%、34%，其降干劲还要求零基回合 ≥12。以上是各自模型的抽取权重，受触发时点和候选集影响。塔克的 40% 重复、条件 10% 升干劲仍按[独立配置](../data/island_config.toml)，不得叠加通用友人事件。

三局取 `play_timing=1` 且事件号为 10002 或 20000，再以开局卡组和塔克卡号分组。按编组内连锁、普通非连锁、塔克独立、来宾排列，日服短局 6/0/1/2，台服短局 6/2/1/1，完整局 9/4/0/2。合计 **21/6/2/5**。建议仅在抽中支援事件后，将此比例作为试验起点，再按符合条件的来源归一化。两局只到 T23、24，不能当作整局概率。未建模的卡或选项需明确报缺口，不能改发另一笔奖励。

两服主表按普通五训卡号关联 `single_mode_story_data`，检查 `800000000 + 卡号 × 1000 + 段数` 的独立剧情编号。台服 466 张中 R 125 张没有这种专属段，SR 89 张各两段，SSR 249 张各三段，30244、30258、30270 只见一段。日服 538 张中对应数量为 135、101、295，另有 7 张只见一段。可把主表用作候选上限，不能由剧情数推出触发率。大祭的引擎 [全局段数](../umaai_next/crates/umasim/src/game/base/mod.rs)及 umasim 按稀有度分配 2/3 段的做法均不覆盖这些例外。

### 休息、外出、伤病

| 行动 | 大祭与共用引擎 | umasim 与本地观测 |
|---|---|---|
| 普通休息 | [引擎](../umaai_next/crates/umasim/src/game/base/action.rs)按 +30/+50/+70 抽取，权重为 18/57/25 | [四档](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L154-L196)为 +70、+50、+30、+30 且干劲 −1，对应 25/62/10/3。本局两次均 +50 |
| 普通外出 | 三个事件等概率。T25 起从未抓过娃娃时另有 33% 机会 | [合并同项](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L182-L196)后，干劲 +2 占 40%，干劲 +1 配体力 +10/+20/+30 分别占 48%/8%/4%。不影响塔克外出及合宿外出 |
| 加练 | 大祭 `game/train.rs` 第 955–976 行及[引擎](../umaai_next/crates/umasim/src/game/mod.rs)在训练成功且不在 T37–40、61–64 时尝试 15% 加练。选一本项 +5、体力 −5、理事长牵绊基础 +5，另可解除变胖。选二回体 5 | [通用回体](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L529-L535)本身不检查成败，约 20% 给 5，也会经[岛训练入口](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L132-L155)触发，不能作为实机加练概率。三局 68 次成功普通五训见 7 次 7017，均选二。两种模型不能叠加 |
| 非智重伤 | [现行入口](../crates/island-core/src/game/events/mod.rs)保留已批准的失败率分界，重伤附加两项依赖外部输入 | [参考分支](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L103-L130)仅作严重度和随机扣减对照。三局样本不能确定重伤实际抽法 |

台服短局 T16 `501009519` 降干劲同时根性 −5，完整局 T67 `501029518` 为体力 −10。完整局 T42 的 7019（501029516）本次选二，体力 +30 和技能 Pt +10。按剧情拆分效果，以免统一掉干劲模板或重复计算爱娇造成偏差。

## P7 赛果、奖励和粉丝

### 先分清参赛、获胜和达标

- 大祭 `crates/matsuri-core/src/game/settle.rs` 第 320–351 行调用[引擎生涯结算](../umaai_next/crates/umasim/src/game/base/mod.rs)，排入奖励并按获胜登记，未模拟名次分布。[胜场掩码](../umaai_next/crates/umasim/src/game/uma.rs)只覆盖普通赛程，URA 三轮不在位段内。大祭 `data/events.json` 的通用目标奖励为五维各 5 和技能 Pt 72，岛端[未启用模板](../data/events.json)为各 7 和 67。两套都与本局实结有差异。
- [umasim 的比赛](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L199-L251)也只给一个结果。三局共 16 场首轮记录全胜、`continue_num=0`。实录不够估计胜率或重试次数。出道任务可只要求参赛，出道未胜还会影响 T13 的未胜利赛，不能一概判负。
- 自选赛保留[岛端资格与限期](../crates/island-core/src/game/racing/mod.rs)。[umasim 普通日](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L27-L53)只取[按基础头名粉丝降序](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/data/Store.kt#L56-L60)的第一项，无法替代实际报名列表。日服 109001 的 T23 要求粉丝至少 3,000，出道后只有 1,447，T20 自选 G3 实得 5,994，随后剧情再增 500 至 7,941。
- URA 主表三组 10001/10002/10003 每组 41 场，头名粉丝基数各为 7,000、10,000、30,000。[参考模型](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/data/GoalRaceLoader.kt#L41-L63)用了占位赛道。本局三场为 2008/2114/2211，均为草地英里。此前草地英里与中距离各 5 场，平票规则与三轮路线约束仍需样本。

### 可复用的赛后奖励

[分级基数](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L213-L251)先在五维中不放回选定若干项，五维和技能 Pt 分别乘 `(100 + 赛后加成) / 100` 后向下取整。以下为折半前数值。手工录入 P4 已知结果时不再乘第二次。

| 赛事 | 原模型基础奖励 | 台服 102902，加成 31% |
|---|---|---|
| 目标出道、Pre-OP、OP | 3 项各 3，技能 Pt 30 | T12 三项各 3，技能 Pt 39 |
| 目标 G2、G3 | 4 项各 3，技能 Pt 35 | T38 四项各 3，技能 Pt 45 |
| 目标 G1 | 五项各 3，技能 Pt 45 | 8 场各 3，技能 Pt 58 |
| URA 三轮 | 五项各 10，技能 Pt 40/60/80 | 各 13，技能 Pt 52/78/104 |
| 自选 OP 级、G2/3、G1 | 随机一项 5/8/10，技能 Pt 30/35/45，体力 −15 | 本局没有自选赛。日服 T20 另有实结 |

[台服 13 场](../tests/fixtures/race_results.json)首笔技能 Pt 共 782，发展 Pt 另计 495。[岛端预览](../crates/island-core/src/game/commands.rs)及 [umasim 无人岛计算](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L35-L77)均将发展 Pt 留在 T3–60。另一台服局 T12 赛后加成 30%，首笔三维各 3 和技能 Pt 39。若本场是自选赛且此前两回合均参赛（含目标赛），[umasim](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L199-L206)再扣一级干劲。两仓模板还另有 −5/−20 体力的第二选项，权重 33/66，归一化后为 1/3、2/3。均无本地实录证明这些额外分支在岛上普遍成立。

**日服出道反例。** 日服 T12 节目 1165 为等级 900 的札幌草地 1800。赛后加成 50%，`501090303` 单笔五维从 409/311/155/223/227 变为 413/315/159/227/231，技能 Pt 从 662 增至 729。按出道参考模型只会随机三项各 +4 和技能 Pt +45。实得数值与 G1 档相容，不能据此修改赛事等级。日服 T20 节目 633 则符合力量 +12、技能 Pt +52、体力 −15。原卡组 30322 缺本仓卡表，赛后加成按实际等级查主表，P4 用替代卡组只验入账。

### 粉丝为什么另列

两服主表按 `single_mode_program.fan_set_id = single_mode_fan_count.fan_set_id` 连接，取 `order` 为实际名次的 `fan_count`。统计时限制 `1 ≤ order ≤ race.entry_num`，日服 1,118 场共 17,011 个有效名次，台服 1,097 场共 16,705 个。用本局卡片经验、等级表、`support_card_effect_table` 词条 15/16 和已解锁固有复算，台服完整局的赛后及粉丝加成为 31% 和 55%，台服短局为 30% 和 60%，日服短局为 50% 和 95%。

[umasim 粉丝公式](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L249-L251)相当于基础粉丝 × 卡组倍率 × `[1, 1.09)` 均匀随机值后取整。台服 T70 和 T78 同为头名基数 30,000、粉丝表 36，乘 1.55 后分别实得 51,615 与 49,290，对应倍率 1.11 与 1.06。前者超过参考上界 50,685。T38、44、54、70 约 1.11，分属四个赛场和四张粉丝表，不能直接按赛场固定。

把 16 场实得反推的倍率保留两位小数，再截整，台服 T54、57、69、74 各少 1。改为四舍五入时，台服 T38、日服 T12 各多 1。此处只用于排查取整，不能把实得反推倍率作为生成算法。

## S8 实机链路

12 月完整局的本机插件包 SendGameStatusPlugin 为 2026.11.15，与局包版本相符。另有 PioneerScenarioAnalyzer 2026.10.31.1 和 EventLoggerPlugin 2026.11.20。检出的写出插件源码为 2026.12.3。实录的 `review.complete` 为真，`frameCount` 却为 0。局包只有终局和索引，`thisTurn.json` 仍是 12 月 7 日的剧本 15。终局的 139 条行动摘要缺 12 次岛训练和 5 次计划，不能据此重建行动序列。

| 应识别的输入 | 12 月 17 日 365 份响应中的观测 | 建议处理 |
|---|---|---|
| 多选剧情 | 29 次，19 次状态 1、10 次状态 5，均带主页 | 优先判断待处理事件和选项，避免误报训练建议 |
| 建设窗口 | 5 次 `check_event` 状态 35，无待处理事件，T3、12、24、36、48 | 按 `priority` 保存整份有序计划。提交响应已是 T3、13、25、37、49 |
| 普通主页 | 状态 1、无待处理事件、有主页，78 次。其中 73 次来自 `check_event`、4 次来自 `exec_command`、1 次来自 `planning` | 五训、岛训和比赛分别判定，不能只看 3101 启用标志 |
| 中间态 | 5 次状态 34 在评价前。检查结果、T72 的 39/38 均不等于当日行动窗口 | 只更新进度。缺主页的响应不得强行构造五格行动面板 |

以上是离线从原始响应复原的分类，尚未写出这些回合帧。建议先做离线转换和逐字段核对，随后扩展现有插件，用 `baseGame + pioneer` 描述当下可见状态。首次接入只做状态核对。

| 层 | 已核实的缺口与源码定位 | 后续验收 |
|---|---|---|
| 插件注册 | 同级仓 `SendGameStatusPlugin/ScenarioType.cs`、`Class1.cs` 第 53–79 行缺 11 的回合入口，通用终局分开注册。可参考 `EventLoggerPlugin/Class1.cs` 第 79–104 行 | 覆盖开局、加载、训练、岛训练、事件、规划及评价路径，识别 `*_common` 与同级剧本段 |
| 角色和面板 | `GameGlobal.cs` 第 56–90、277–287 行缺 3601–3605 映射与剧本 11 上限。`GameStatusSend_Base.cs` 第 256–276、365–378、421–500 行依赖前五指令和上限表，未识别塔克，额外 PJ 被合并 | 使用实际上限，保留额外 PJ 身份、海之家、独立岛训标记、券、设施路线和临时效果。5 次检查点实录均无主页。演出相关响应即使带主页也须先判阶段和待处理事件 |
| 跨回合状态 | `EventLoggerPlugin/Class1.cs` 第 573–611 行在状态 1 且两套五训齐备时，T25、37、49 各预加四次进度。预测等级不符时改用实际等级并清零余数。本局只有 T24、48 大好评提升等级，T37 有丢失余数的风险。其 `EventConstants.cs` 首遇列表没有 809049001，`EventLogger.cs` 第 584–586 行据此挑选关键事件，第 921–931 行只保留胜场 | 最终训练计数 46 含 10 次合宿及 URA，普通成功只有 36。分别恢复实际成功次数、全部赛果和塔克进度 |
| 接收端 | [帧还原](../crates/island-core/src/game/restore/mod.rs)固定为 Train，无建设状态。[在线示例](../crates/island-ai/src/lib.rs)仍用样例训练员。[CLI](../crates/island-cli/src/main.rs)遇 50 毫秒空闲就退出 | 按[通道语义](../umaai_next/crates/umaai/src/protocol/channel.rs)区分实时超时和回放结束。按局号过滤旧终局，坏帧后继续等。未取得中途加载样本前，历史不全只显示，不推荐 |

**实包与类型声明的差异。** 本局 T72 `pioneer_live` 带 11 条主页指令，仍处于状态 38。T73 `pioneer_complete` 带 9 条主页指令且有待处理剧情 400011109，处理后下一次 `check_event` 才是行动窗口。本地 `UmamusumeResponseAnalyzer/UmamusumeResponseAnalyzer/Gallop/SingleModePioneerPioneerCompleteResponse.cs` 的 `CommonResponse` 未声明 `home_info`。不能从类型缺字段推断实包没有主页，也不能从有主页推断已经可以行动。

首遇要识别本局 T7 的 3101。仅补塔克卡号 30257、10128 仍会遗漏岛训首遇，见 `GameStatusSend_Base.cs` 第 531–566 行。结合原始首遇故事、`is_outing` 和 `story_step` 恢复。写出时将游戏回合减 1，超过 1200 的显示值和上限按 `2 × 显示值 − 1200` 换算，接收端不能再折算一次。依据为同文件第 274、298–313 行与 `EventLoggerPlugin/ScoreUtils.cs` 第 18–21 行。

其他仓的源码位置均指本机同级检出，大祭 `game/` 简写指 `umaai-matsuri/crates/matsuri-core/src/game/`。本次没有修改写出插件、安装组件、开实机监听或启用 AI。
