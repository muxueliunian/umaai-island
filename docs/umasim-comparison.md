# mee1080/umasim 无人岛机制对照

2026-12-18 核对 [mee1080/umasim 的 main 快照](https://github.com/mee1080/umasim/tree/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc)。[剧本登记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/Scenario.kt#L211-L228)中的 MUJINTO 对应游戏剧本 11「無人島へようこそ -DESIGN YOUR ISLAND-」，共 78 回合。上游[日文调查笔记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L1-L17)、剧本代码、通用逻辑和测试等 45 份原文保存在本机已忽略的 `target/references/mee1080-umasim/`，保留原目录和行号。清理 `target` 会移除本地副本，文中链接固定到同一提交。初次调查只做静态阅读和独立数值复算。S6 随后运行了本仓 Rust 对拍，没有编译或执行上游程序。

**已采用上游训练算例和部分事件参数，保留本仓建设与训练结算。** 笔记、模拟器和测试同属一个项目。游戏规则的判断以[客户端与两服主表](client-evidence.md)、[台服完整对局](run-2026-12-17.md)及[已有证据](intake.md)为先。本文记录差异和候选，不改变[本仓机制](mechanism.md)。

## S6 采用范围

| 编号 | 已确认的离线口径 | 保留的限制 |
|---|---|---|
| A　训练与建设 | 保留现有发展 Pt、节点、额外 PJ、体力取整和设施表。加入 272 条外部预览回归 | 部分输入重复。普通速、耐、力 Lv5 和根 Lv4 仍缺本局预览 |
| B　临时擅长率 | 同训 +60 和事件 +20 默认乘算 1.92，可切换为加算 1.80。事件 +20 限下一游戏回合 | 发放记录不能证明叠算或实际落位概率 |
| C　塔克 | 解锁 5% / 50%，重复 40%，触发后 10% 提升干劲，均可配置 | 仍属模拟概率。五段外出本体与追加各自结算 |
| D　灵感 | 按实际卡池区分技能、属性和额外次数，技能等级累加至 Lv5 | 选卡、选组和额外次数抽取规则待核 |
| E　评价和结局 | 按本局核对大好评与最佳结局，低档沿用笔记作为假设 | 低档与多链接选法缺实测 |
| F　卡片 | 接入 108、109、110、114、116 型共 18 张。已学技能须另给 | 11 张缺固有实现，遇到时明确报错 |
| G　二期清单 | 两种五项全开顺序与海之家 Lv2 配对比较 | 只比较 T24 状态，未改变默认建设策略 |

另按用户确认的失败处理，非智力训练失败时，行动前显示失败率达到 30% 走重伤分支。比赛按胜利档模拟。

## 训练算例复算

[测试目录](https://github.com/mee1080/umasim/tree/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonTest/kotlin/io/github/mee1080/umasim/scenario/mujinto)有一个专用基类，9–20 号文件各有一个测试方法，合计 272 组上下层预期。按[专用基类](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonTest/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculatorTest.kt#L29-L109)与[通用断言](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonTest/kotlin/io/github/mee1080/umasim/scenario/CalculatorTestBase.kt#L34-L45)读取位置、额外 PJ、牵绊、设施和预期，仅比较五维与技能 Pt。下表记录 S6 开发前按文本输入的独立复算。S6 已接入 30227，现由 [Rust 对拍](s6-validation.md)从面板输入直接计算两层，272 条均通过。

| 范围 | 样例数 | 逐项复算结果 |
|---|---:|---|
| S6 前已支持的卡面 | 262 | 岛训练 248、岛合宿 9、普通训练 5。下层 262/262 组一致，共 1,572 项 |
| 另算 30227 固有 | 10 | 按[第 14 号文件](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonTest/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculatorTest14.kt#L7-L36)给定的 3 个速度技能在程序外补算，下层 10/10 组一致，共 60 项 |
| 全部上层 | 272 | 固定预期下层，按设施状态、友情设施种数及评价加成复算。272/272 组一致，共 1,632 项 |

复核采用[本仓日服卡面](../data/cardDB.json)、[成长率](../data/umaDB.json)、[设施与训练表](../data/island.json)，按[训练增益](../crates/island-core/src/game/training/mod.rs)、[分项折算](../crates/island-core/src/game/training/support.rs)及[有效位数处理](../crates/island-core/src/game/training/numeric.rs)逐项计算。取样角色为 105202，仅第 19 号文件为 104402。第 18 号的 30082 和第 20 号的 30151 各一突，其他卡四突。改用浮点连乘后[加 0.0002](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L250-L261)也能匹配这批岛训练算例，不能从中唯一确定取整次序。

- 岛训练 258 组按卡类和牵绊重建友情设施种数，海之家额外加成 0%、25%、65% 各有 253、4、1 组。[第 17 号的例子](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonTest/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculatorTest17.kt#L418-L431)有三种设施触发友情，未建海之家，技能 Pt 为 96 + 19。[第 19 号的例子](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonTest/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculatorTest19.kt#L121-L138)有三种设施触发友情且海之家为 Lv1，技能 Pt 为 91 + 81，其中上层为 `floor(91 × (25 + 65) / 100)`。
- 所有样例中，下层最大值为 96，上层为 81。六项设施各自的最高等级按速、耐、力、根、智、海之家排列为 3、3、3、2、3、2。[合宿用例](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonTest/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculatorTest20.kt#L23-L71)只有一套设施状态。未覆盖熟练路线、四种以上友情设施、单层 100、跨 1200、发展 Pt、体力或随机概率。[普通训练用例](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonTest/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculatorTest19.kt#L38-L71)只到 Lv2。

## 不宜照搬的规则

| 项目 | 对照与依据 |
|---|---|
| 岛训练发展 Pt | [笔记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L229-L241)与本仓对岛训练用每人 3 Pt（加成前），[行动代码](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L35-L75)对岛训练和普通训练都用 6。固定[台服样例](../tests/fixtures/training/dec17.json)中按已建设施映射的屋外名单、屋内名单、评价加成与屋外友情，只替换系数。用 3 时预览 33/33、实选 9/9 相符，用 6 时为 0/33 和 0/9。T15 的 8 人岛训实得 88，替换后为 113。T56 参训 18 人，评价 15%、友情 20%，实得 153，替换后为 226 |
| 建设计划与节点 | [费用简表](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L130-L138)和[后文分路线费用](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L432-L439)有矛盾，后者符合[升级表](../data/island.json)。[上游计划](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoScenarioEvents.kt#L41-L79)只要买得起一项就继续选，遗漏[仅够熟练路线时可提前提交](client-evidence.md)的情形。[前半节点](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoStatus.kt#L260-L307)先建再累计，套到[台服 T15](run-2026-12-17.md)会在 200 Pt 节点提前建成耗费 300 Pt 的海之家 Lv2。实录设施不变，扣券后仍补券。[本仓](../crates/island-core/src/game/construction/plan.rs)按可支付的前缀建成 |
| 预算档位 | [笔记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L367-L377)按塔克 Lv41 划分，[代码](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoStatus.kt#L233-L237)判断卡片的 `maxLevel`。[预算数值](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoStore.kt#L223-L227)与本仓四档中三个不同的预算序列相符。三突但实际未到 Lv41 时如何分档，仍应查实局 `deck_id` |
| 额外 PJ | [笔记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L88-L94)写五名加友人、团体人数。[剧本](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoScenarioEvents.kt#L87-L96)调用[通用增员](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/ScenarioEvents.kt#L115-L123)补到 10、13、16 名非外出类角色。五张普通卡加塔克时，额外 PJ 只有 5、8、11 名。两服 T3 有 6 名，台服完整对局后续为 9、12 名 |
| 入屋与牵绊 | [笔记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L251-L267)要求检查设施是否建成，并写到全卡加牵绊。[预测代码](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L102-L129)把五训缺席者排入海之家，未检查海之家是否建成，也未把未建格上的人转为屋内候选。[岛训结算](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L138-L154)走[仅给参与名单加牵绊](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L323-L339)的通用路径。日服 T6 和台服 T7 都有未参训仍加 10 的例子，与[本仓全队牵绊](../crates/island-core/src/game/roster.rs)相符 |
| 上限与海之家 | [笔记的智力上限](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L23-L25)为 1350，[本仓主表](../data/island.json)的智力上限增量为 100，无继承为 1300。[笔记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L296-L308)和[代码](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L279-L289)在五种友情设施给 80%，[设施表](../data/island.json)第 817–846 行五种为 75%、六种为 80%。该表不能证明这些档位在所有卡组可达 |
| 本能路线擅长率 | [笔记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L152-L178)的 Lv3、4、5 岛合宿加成为 60、80、100，与[主表](../data/island.json)中夏合宿及 URA 时期的记录相合。[代码](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoStatus.kt#L112-L137)将普通值叠上另一组值，得到 80、100、180。本仓按时期择一，尚无足够样本辨别抽签权重 |
| 灵感发生率 | [上游](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L372-L386)的灵感概率计算未读取评价会增益，岛合宿又将[含海之家的合宿增益](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoStatus.kt#L167-L189)与海之家常规增益相加。其[回合更新](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L53-L65)在[重新分配前](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/Simulator.kt#L99-L104)抽标记，使用上回合的时期与[原位置](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/ScenarioCalculator.kt#L266-L269)。[本仓](../crates/island-core/src/game/roster.rs)对卡面、评价和设施使用加算近似，真实概率仍待核定。熟练 Lv5 的全领只适用于对应岛合宿训练，不扩展到 3101。本局 T56、71 的 3101 均有多张标记而只领一人 |
| 合宿等级与失败率 | [上游合宿](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoStore.kt#L39-L60)用设施等级，无设施时用 1，传入[等级固有](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/Calculator.kt#L88-L106)。本仓合宿有效等级为 5。上游[失败率](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L143-L151)先乘降低系数再截顶，[本仓](../crates/island-core/src/game/training/numeric.rs)先截顶后乘。例如基础失败率为 130%、降低 20% 时，两种算法在无偏移下分别为 99%、80%。325 个训练候选都未触及该边界，两种顺序均能解释本局 |

**人员分配。** 固定本局 38 张可行动的岛训练面板，若按上游只把缺席者送进海之家，20 张会把未建格上的人放错位置，其中 14 张连总人数都会改变。[上游入屋分配](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L105-L116)优先安排缺席者中的友人，笔记对这一点仍存疑。[位置权重](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/Calculator.kt#L241-L275)把缺席和五训一起抽，对[额外 PJ](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L217-L225) 也传入海之家修正。本仓[先判缺席](../crates/island-core/src/game/traits.rs)，额外 PJ 维持 50 / 550，约 9.1%。[完整对局](run-2026-12-17.md)对应的 63 张自由面板共 49 / 576 人次缺席五训。缺席率与同类入屋优先级均为未证假设。

### 普通训练基础表与体力

[上游训练表](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoStore.kt#L9-L35)与[本仓训练表](../data/island.json)的 25 档逐项比较五维、技能 Pt 和体力，6 档共 10 个字段有差异。下表只列不同的分量。[台服实录](../tests/fixtures/training/dec17.json)上的预览数按普通指令和对应等级统计，不含岛合宿。预览符合本仓计算，不能单凭覆盖次数证明基础值唯一。

| 档位 | 分量 | 上游 | 本仓 | 本局预览 |
|---|---|---|---|---:|
| 速度 Lv5 | 体力 | −15 | −25 | 0 |
| 耐力 Lv5 | 耐、根、体力 | 14、5、−15 | 13、7、−26 | 0 |
| 力量 Lv3 | 耐 | 3 | 4 | 17 |
| 力量 Lv5 | 体力 | −15 | −26 | 0 |
| 根性 Lv5 | 速、力、体力 | 5、4、−15 | 3、3、−26 | 16 |
| 智力 Lv5 | 速 | 6 | 7 | 7 |

固定[台服实录](../tests/fixtures/training/dec17.json)的卡面、人员和设施，只替换普通训练基础行。363 个候选中有 39 个显示变化，按上下层相加后的属性计共 55 项，不计体力。T42 实选力量 Lv3 的耐力从 9 + 2 = 11 变成 7 + 2 = 9，见样例第 453–463 行。

单独比较体力时保留本仓基础值。[上游](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/Calculator.kt#L211-L238)先截去减免量的小数，[本仓](../crates/island-core/src/game/training/support.rs)先应用减免，再向零截取最终体力变化。325 条普通训练和岛合宿预览中，改用前者有 24 条多扣 1，其中 7 条实际选取。T49 速度 Lv3 基础 −22，减免 20%，实得 −17，先截减免会变成 −18，见样例第 531–541 行。

**词条折算与跨 1200。** 上游[对岛训练的训练效果和干劲效果](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L236-L271)按整卡折算，[本仓](../crates/island-core/src/game/training/support.rs)按词条分别折算。以满破 20046 的训练效果 10%（含常驻 5%）为例，在速度格对技能 Pt 的 50% 权重下，分别取整得到 2 + 2，整卡取整得到 5。这个差异是构造例。上游[岛训练结算](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L117-L126)会合并上下层，本仓[跨 1200 逐层折半](mechanism.md)，T66 的速度为 21 + 22，合并再折半会多 1。

**失败惩罚。** [上游](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L103-L130)以 30% 为非智力训练轻重惩罚分界。[其通用路径](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L313-L342)在失败时仍处理参训者、灵感和友人事件。本仓[训练失败](../crates/island-core/src/game/training/mod.rs)只登记相应惩罚，[行动后事件](../crates/island-core/src/game/events/mod.rs)结算非智力轻重伤。智力在训练时按表回体。[台服短局](client-evidence.md)的失败只覆盖个别情形，不能推定完整分布。

## 卡片固有

按[本仓卡表](../data/cardDB.json)的 `uniqueEffectParam[0]` 对齐上游编号。S6 开发前，[训练计算](../crates/island-core/src/game/training/support.rs)未接入的 29 张卡分属 15 类，在上游可找到[效果说明](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/data/SupportCardSpecialUnique.kt#L18-L38)及[相关计算分支](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/data/SupportCardSpecialUnique.kt#L201-L268)。S6 接入其中 18 张，剩余 11 张详见[数值待核](stubs.md)。

- **按当前状态计算的 8 张卡**涉及[四类训练效果](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/data/SupportCardSpecialUnique.kt#L238-L264)。108 看最大体力（30095、30132），109 看总牵绊（30099、30111、30208），110 看参训支援卡数（30102），114 看当前体力（30115、30169）。[笔记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L309-L319)把 110 对应的参训人数型固有列为待查，本仓按屋内外支援去重且不计额外 PJ，仍待验证。
- **大和赤骥 30227** 的本仓类型为 16，参数为 `[116,1,7,1,3,0]`。[116 型分支](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/data/SupportCardSpecialUnique.kt#L266-L279)按技能类别计数，此卡每个速度技能给智力基础值加 1，最多 3。本仓读取明确提供的已学技能数，缺省为零。第 14 号文件中有 10 组让它参训。把技能数改为 0、1、2，10 组的智力均会偏低。第一个[海之家算例](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonTest/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculatorTest14.kt#L23-L36)分别为 17、19、20，输入 3 时为预期的 21。样例只给了 3，无法验证其他档位或如何统计已学技能。116 型涉及本仓 10 张卡。上游[实际推演](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationState.kt#L197-L202)以技能 Pt 除以 140 估算三类技能数，可能将同一笔资源重复计入。
- [107 型](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/data/SupportCardSpecialUnique.kt#L73-L83)的低体力友情与[117 型](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/data/SupportCardSpecialUnique.kt#L142-L162)的总训练等级均留有参数解释 TODO。其余类型还涉及落位、状态和时点，应分项验证。
- **等级型固有**还需另核。上游[岛训练](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L102-L120)沿用[第一个训练位的等级](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationState.kt#L185-L192)，[本仓](../crates/island-core/src/game/training/mod.rs)取普通五训最高等级。T49 速度 Lv3 而最高 Lv5，本局卡组没有对应固有，无法裁决。[作者也列作待查](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L309-L319)。

## 事件与奖励怎么核对

以下记录 S6 取舍所依据的原始候选。实录取自[12 月 17 日台服对局](run-2026-12-17.md)，比较每个待处理事件前后相邻的有效响应。读表版本见[两服主表与客户端](client-evidence.md)。五维按速、耐、力、根、智排列。表中技能 Pt 均不含下一事件。

### 灵感要按来源分账

[上游训练灵感](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L469-L511)的普通分支先在标记卡中随机选一张，再从未满级技能和一个属性选项中等概率抽取。[随机支援卡灵感](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L965-L972)先在非外出类卡中随机挑一张。本局能核对发了什么，不能据此确认每个选项等概率，或每次建设必发。

从两服 `single_mode_hint_gain` 取本局五张普通卡的 42 行，按卡号与 `hint_group` 合成 31 组技能和 5 组属性。技能用 `skill_data` 映射到技能组和稀有度。按表内基础等级加当前卡片等级对应的 `support_card_effect_table.type=17`，叠加到已有等级，最高 Lv5。属性组的多行同时发放。按此核对事件前后的差值，结果如下。

| 来源 | 样本 | 可解释的变化 |
|---|---:|---|
| `801000003` 训练灵感，含岛训 | 25 | 指定槽位的 17 次技能、8 次属性全部吻合。T29 与 T71 只看属性组会同时匹配两张速卡，事件明确指向槽 1 |
| `400011106` 熟练合宿 | 2 | T61 匹配槽 4 属性，T77 匹配槽 1 技能。均只有一张标记，未覆盖多人全领 |
| `400011107/108` 建设 | 10 | 6 次技能、4 次属性。T15 建设和训练灵感各给一次 (1,0,1,6,0)，只有后者给灵感牵绊 |
| 五期大好评 | 5 | 扣除各期固定收益及 T60 的全身全霊 Lv1 后，剩余 3 次技能、2 次属性 |

建设与评价没有给出来源槽号。以本局五张普通卡为范围，每笔余量仅有一个匹配组。建设处理顺序 T6、10、15、18、28、30、41 初、44、52、56 对应候选槽 2、5、4、4、4、1、4、5、3、1。五次评价依次匹配 3、4、2、3、1。不可把这个次序固化为轮流发奖。

**卡面数据与灵感池。** 槽 1–5 的卡号为 30260、30062、30263、30019、30044，本局等级为 50、50、50、50、30。两服主表给出灵感等级加成 1、0、1、0、0。若将 [cardDB](../data/cardDB.json) 的 `hintLevel` 值 2、0、2、0、1 直接当作加成再加基础 1，17 次中有 13 次等级错误。五张卡的属性组都可用 [constants.json](../data/constants.json) 的 `hint_event_value` 解释。本仓已按服别和突破档满级恢复[灵感池](../data/hints.json)，区分基础等级与加成。

### 塔克有几笔容易算重

对照[事件笔记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L52-L86)、[外出实现](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/OutingEvents.kt#L300-L352)和[奖励换算](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L411-L435)。两服 `support_card_effect_table` 的 30257 Lv50 事件效果为 +30%（类型 26），回复为 +60%（类型 25）。上游区分五维和体力的做法可参考，但不同事件的技能 Pt 与结局属性仍需分开核对。

| 回合与事件 | 本局直接变化 | 对照结果 |
|---|---|---|
| T7 首遇 `809049001` | 速、耐、力各 +6，体力上限 +4，干劲 +1，塔克牵绊 +10 | 符合[首遇模板](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/OutingEvents.kt#L93-L105)的基础 5 乘 1.3 后截整 |
| T20 行动前解锁 `809049004` | 速、耐、根各 +6，牵绊 +5，幸运体质、直線回復 Lv5，外出开启 | 笔记列出两个选项，上游代码只走回复分支，本局走另一项 |
| T25 行动前 `809049021` | 速度 +13，体力 99→104 触顶，牵绊 +5，端緒 Lv3 | [新年模板](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/OutingEvents.kt#L595-L621)存在，[上游循环](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/Simulator.kt#L99-L105)未接回返回状态。本局不能推出未触顶时的回体量 |
| T32、41、46、55、68 五段外出 `809049011–015` | ① 耐 +45、体 +32、上限 +4。② 速 +39、体 +32、活路を拓く！Lv2。③ 五维各 +10、技能 Pt +13。④ 耐根各 +19、体 +40。⑤ 力 +39、体 +48、干劲 +1、パスファインダー Lv3 | 依次给五张普通卡 +20、20、30、20、120 临时擅长率。第三段为属性分支，上游代码保留基础技能 Pt 10，少算 3 |
| 前四段之后 `400011111` | 各另给技能 Pt +3，发展 Pt 依次为 80、0、80、0。T46 技能 Pt 实际为 1474→1487→1490。T68 无追加 | 保留 T60 截止。两服 `outing_effect` 给出 Lv41 起 80 或 0，更低档 30 或 0。上游五段均生成 80 或 0 的选择，两项都会[另发技能 Pt +3](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L395-L408)，缺少 T60 截止判断。照用会让 T68 多得 3 技能 Pt |
| T78 完成五段后 `809049022` | 速、耐、根均已过 1200，各显示 +9，技能 Pt 4059→4124 | [结局实现](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/OutingEvents.kt#L661-L684)只看已解锁，给 18 再乘 1.3 得 23。把 18 当最终折半前增量可解释这次 +9，19 也可以。未满五段的 10、10、10 和技能 Pt 40 仅见于笔记 |

**临时擅长率。** `809049032` 在首遇后的 23 次同训中发生 13 次（普通 4/10、岛训练 7/11、合宿式 2/2），耐力 10 次显示 +6、3 次已过 1200 显示 +3。13 次触发前干劲都已满。按[既定规则](mechanism.md)，事件 +20 只在下一游戏回合有效，目标赛也消耗该回合。同训 +60 仅给实际同训普通卡，13 次事件中有 12 次在同卡上同时观察到 +60 和 +20，合计 46 卡次。T62 仅塔克和额外 PJ 同训，仍出现五张普通卡各 +20。

[上游累加临时值](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L952-L963)后，[下回合主位置抽签](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L192-L239)没有读取临时值，只有分身位置读取。[主位置入口](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/ScenarioCalculator.kt#L227-L230)只向剧本传入卡种。原附件 §8.1 主张 1.6 × 1.2 = 1.92，上游存储方式对应 1.80。这两个数都是擅长位权重倍率，发放记录本身不能判定实际算法。[解锁概率](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/SimulationStateUpdater.kt#L77-L89)在牵绊低于 60 时取 5%，达到 60 时取 50%。[重复事件](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/OutingEvents.kt#L93-L104)取 40%，触发后 10% 提升干劲。这些是模拟参数。

### 评价、结局与非训练行动

- **评价与结局。** [笔记](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L90-L126)与用户附件 §6、§9 的好评档一致。五期分别给五维各 5、10、15、20、25，技能 Pt 30、60、75、100、150，第五期另有末脚 Lv2。含好评的结局为五维各 45、技能 Pt 420、あるがままに Lv3。本局只覆盖五次大好评，基础五维各 10、15、20、25、35，技能 Pt 60、120、150、200、300。T78 剧本结局单独结算，符合各 55、技能 Pt 540、本能の懸け橋 Lv1。[上游一律走大好评和最佳结局](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoScenarioEvents.kt#L81-L101)，不能验证低档。首次规划也经过其随机灵感调用，实录 T3 入队无这笔收益。
- **链接技能。** [上游固定发塔克技能](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoScenarioEvents.kt#L28-L35)。本局 T64 结束后赠两券，T65 以三券开局。T65 行动后 `400011023` 才给アガッてきた！Lv1。笔记列了六名角色，但本局未验证多链接选法。
- **比赛。** [上游胜利奖励模板](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L199-L247)给出出道、G2/G3、G1、URA 三战的基础技能 Pt 30、35、45、40、60、80。代入本局赛后加成 31% 后逐项截整为 39、45、58、52、78、104，与 13 次目标赛胜利的首个赛后事件相符。前十次另有理事长牵绊 +4。T60 前八场的发展 Pt 来自后续 `400011105`，不能重复发放。本局没有自选赛及败赛。[日服短局](client-evidence.md) T20 已有海之家 Lv1 自选赛发展 Pt 589→610，Lv3 仍只有预览。
- **休息和合宿。** S6 [行动后事件](../crates/island-core/src/game/events/mod.rs)对普通休息沿用引擎三档，合宿外出固定回复 40 体力、干劲 +1。两服 `single_mode_training_effect.id=11057–11059`与[上游合宿回复](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/simulation2/ActionPredictor.kt#L154-L180)都支持指令 3606 回体 40、干劲 +1。本局未实选。普通休息 T5、T9 都在后续事件回体 50。上游给四种休息结果分配 25、62、10、3 的权重，分别回体 70、50、30、30，最后一种另降一档干劲。权重仅可作模拟假设。

## 建设与用券基策

[选择器](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/ai/MujintoActionSelector.kt#L290-L358)逐项取最高分，同分按[候选生成](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoScenarioEvents.kt#L46-L78)与[训练顺序](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/data/common.kt#L23-L35)取第一项。将这组优先级套用本仓[升级费用和进度线](../data/island.json)，假定 `deck_id=3` 且各期满额，升到 Lv3 时均走本能路线，可得到以下清单。数字为本期单项费用，单位 100 Pt。

| 期次 | 建设顺序 | 费用 | 前半线可建成 |
|---|---|---|---|
| 一 | 海之家、速、耐 | 2 + 1 + 1 | 海之家 |
| 二 | 力、智、速、耐、根 | 1 + 1 + 1 + 1 + 1 | 力、智 |
| 三 | 速、力、耐、根 | 2 + 1 + 2 + 1 | 速、力 |
| 四 | 速、耐、力 | 2 + 2 + 2 | 速 |
| 五 | 速、耐、根 | 3 + 3 + 2 | 速 |

[实录计划](../crates/island-core/src/game/replay/reference.rs)首期也选海之家、速、耐。第二期同花 500 Pt，实录把海之家、速、耐都升到 Lv2。按上游基策，第二期满额可建齐五项训练设施。海之家保留 Lv1，速、耐仍升到 Lv2，另外三项建至 Lv1，根性要等满额才建成。前两期预算只有 300 + 400 时，照用同一优先级会漏根性。若首期建海之家和速度，第二期把四项未建设施各建一级，便能以总计 700 Pt 建齐六项。

这局卡组是两速、一耐、一力、一根加塔克，没有智卡。沿用表中首期，第二期另测 **力、根、速、耐、智**。两种全开顺序都花 500 Pt，满额时设施相同。差异在 200 Pt 的前半线，力和根会先建成。短程结果见[配对实验](s6-validation.md)，长期收益未验证。

用券可比较[距下次发券的点数](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/ai/MujintoActionSelector.kt#L216-L259)、[合宿与 URA 前剩余可用回合以及三种设施友情](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/ai/MujintoActionSelector.kt#L366-L417)。[旧调参脚本](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/optimize/old/optimize_mujinto.py#L6-L38)固定卡组并调整权重与阈值，没有比较建设顺序。上述清单可作[基策对照](dev_plan.md)，现有材料无法判断终局优劣。

## 原文定位

- [调查笔记中的设施与发展 Pt](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L130-L249)、[岛训练及岛合宿公式](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L251-L364)、[评价表](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L367-L383)、[建设方案举例](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L466-L496)。
- [行动计算](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoCalculator.kt#L174-L325)、[设施状态](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoStatus.kt#L20-L125)、[训练与预算表](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoStore.kt#L210-L235)、[回合事件](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/core/src/commonMain/kotlin/io/github/mee1080/umasim/scenario/mujinto/MujintoScenarioEvents.kt#L21-L39)。
- 作者[允许转载笔记并说明不保证正确](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/data/mujinto_memo.md#L509-L512)。[项目自述](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/README.md#L7-L9)标明 AGPL v3，另见[许可证原文](https://github.com/mee1080/umasim/blob/38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc/LICENSE#L1-L16)。
