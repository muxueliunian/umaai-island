# 无人岛 S0 证据与待确认项

核对日期为 2026-12-17。附件《无人岛剧本专属机制说明.md》为讨论稿，章节号可回查原件。计算和交互有争议时保留差异；外部实现、其测试和同一批样本不算三份独立证据。公开材料只作核对依据，仓库未收录用户原始对局或外部仓的程序。

## 证据分级

| 类别 | 可以确认 | 仍需验证 |
|---|---|---|
| 官方资料、游戏帮助转录 | 操作含义、约束和大致时点 | 隐藏公式、事件先后次序、概率 |
| 导出表与脱敏对局片段 | 对应版本的数值及所见状态变化 | 未出现的卡组、档位、分支 |
| 上游核对报告 | 作者描述的观测范围、候选公式和限制 | 未公开原始数据能否独立复现 |
| 其他模拟器代码、用户附件、讨论 | 足以构造待测假设 | 不能据此单独确认游戏行为 |

### 可追溯来源

以下 UmaAiSharp 链接固定到 `c8b5f51`。上游[说明](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/README.md#L18-L26)列出未公开材料。这里只核对可见记录、源码和报告，未复跑该仓完整审计。

| 代号 | 来源和覆盖范围 |
|---|---|
| A | [官方介绍](https://umamusume.jp/contents/game/scenario/designyourisland/)说明半年计划、发展 Pt、设施和岛训券。[游戏帮助转录](https://wikiwiki.jp/vip_umamusu/無人島へようこそ%20-DESIGN%20YOUR%20ISLAND-#ifcfb85f)补充计划锁定、费用例外、持券限制和合宿延期，属二手转录 |
| B | [剧本枚举](https://github.com/umaai-project/UmamusumeResponseAnalyzer/blob/d19b50d/UmamusumeResponseAnalyzer/Extensions.cs#L3-L17)登记 Pioneer 为 11。[面板映射](https://github.com/URA-Plugins/PioneerScenarioAnalyzer/blob/0598219/PioneerScenarioAnalyzer/ScenarioDomain.cs#L60-L85)区分普通、合宿指令与发展 Pt 预览 |
| C | [建设表导出](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/src/UmaAiSharp.Pioneer/Evidence/construction-master.jsonl)共 6 种设施、49 条状态、43 条升级边、20 条计划与 40 条进度线。核对时直接按 `deck_id` 和期次读取，不合并未知档位 |
| D | [首期与续期提交](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/tests/UmaAiSharp.Tests/Fixtures/pioneer-planning-snapshots.json#L7-L220)展示 T3 提交不换回合，T12 提交后进入 T13。[进度计算与发券记录](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/development-components-evidence.md#L9-L21)区分建设、比赛和塔克事件 |
| E | [过线窗口](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/src/UmaAiSharp.Pioneer/Evidence/construction-window-fixtures.jsonl#L17)与[后续建设结算](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/tests/UmaAiSharp.Tests/Fixtures/pioneer-runtime-construction.json#L196-L355)由记录 1364 相连。T40 有 216 Pt，新增 101 越过 300。T41 事件 400011108 后 10331→10341，券 0→1。[触发测试](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/tests/UmaAiSharp.Tests/PioneerConstructionTriggerTests.cs#L32-L68)区分普通过线与延期 |
| F | [岛训结算](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/island-action-evidence.md#L9-L24)和[行动快照](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/tests/UmaAiSharp.Tests/Fixtures/island-action-snapshots.json)区分扣券、建设和后发券。主要验证范围为五张普通支援加满破塔克且塔克参与，不能推定其他友人相同 |
| G | [普通与合宿发展 Pt](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/training-turn-evidence.md#L5-L11)、[三模式收益](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/training-modes-evidence.md#L7-L31)和[升级事件](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/training-level-trigger.md#L5-L25)给出候选公式、样本内结果和局限 |
| H | [评价会结算](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/checkpoint-evidence.md#L18-L41)区分提交响应和后续奖励事件。[评审分量](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/development-components-evidence.md#L9-L19)覆盖高评价下的训练等级、理事长牵绊和 PJ 增员 |
| I | [熟练耐力 Lv4 实录](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/tests/UmaAiSharp.Tests/Fixtures/rest-action-windows.json#L8445-L8496)记录 `stateId=10242`，具备两条 type 101 效果。对照[两种面板](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/src/UmaAiSharp.Pioneer/Runtime/PioneerTurnRules.cs#L267-L298)、[岛训标记](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/src/UmaAiSharp.Pioneer/Runtime/PioneerTurnRules.cs#L371-L396)及[领取实现](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/src/UmaAiSharp.Pioneer/Runtime/PioneerScenario.Island.cs#L185-L247)。实录当次为休息，不能证明实际领取 |
| J | [赛程及建设模型](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/pioneer-mcp.md#L17-L23)、[末期券处理](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/src/UmaAiSharp.Pioneer/Runtime/PioneerScenario.cs#L567-L587)与[赛程实现](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/src/UmaAiSharp.Pioneer/Runtime/PioneerScenario.Progression.cs#L107-L116)用于设计测试。胜负、粉丝和路线不照搬其近似 |
| K | [失败分支记录](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/training-failure-evidence.md#L5-L21)仅覆盖特定耐力失败分支，无法外推全部指令、惩罚或失败率 |
| L | 另一份公开的[静态表导出目录](https://github.com/xf8410/umamusume-island-ai/tree/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/)。仅核对字段，未采用该项目的模拟逻辑。重点见[设施效果](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/single_mode_11_facility_effect.jsonl)、[说明文本](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/text_data_cat375_facility_effects.jsonl)、[合宿与岛训练](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/single_mode_11_shima_effect.jsonl)、[评价增益](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/single_mode_11_check_point_eff.jsonl)、[溢出回复](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/single_mode_11_pioneer_pt_bonus.jsonl)和[塔克外出](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/single_mode_11_outing_effect.jsonl) |
| M | [客户端与实录核对](client-evidence.md)记录两服 11 张专表的逐字段比较、台服枚举、日服客户端判断和两局 180 份剧本响应。实录覆盖 T1–24 和 T1–23，设施最高 Lv2 |
| N | [日服官方 FAQ](https://support.umamusume.jp/faq/)中「無人島編」问答说明首期塔克预算、提前提交例外、持券上限与失效时间、资深级 9 月前半赠券和塔克外出奖励的截止时间 |
| O | [2026-12-17 台服完整对局](run-2026-12-17.md)覆盖 T1–78、五期大好评、熟练速度 Lv5、海之家 Lv3 与 13 场目标赛。原始对局仅供本地核对 |
| P | 上游[三模式训练数值](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/training-modes-evidence.md)、[公式与失败率说明](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/docs/training-formula-evidence.md)、[普通基础值候选](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/src/UmaAiSharp.Pioneer/Training/TrainingBaseTable.cs)和[设施作用范围](https://github.com/umaai-project/UmaAiSharp/blob/c8b5f5195b8ad12f4d6dc67df01091cb93694226/src/UmaAiSharp.Pioneer/Training/TrainingFacilityEffects.cs)。用于构造本地训练计算，再与 O 的独立面板和实结核对 |
| R | [mee1080/umasim 对照](umasim-comparison.md)与 [S6 验收](s6-validation.md)。固定版本的笔记、Kotlin 计算与 272 条原始训练算例同源。作为离线假设和数值回归输入，不能独立证明服务端规则 |
| S | [模拟器补全复核](simulator-audit.md)记录卡表与两服主表的条件差异、三个实录样本的友人事件分母、同类友人比较、六项适性及赛程差异。沿用 M、O 的对局和 R 的参考模拟器，未增加独立实机对局 |

## 本次直接核对

两份建设表均为对同一游戏数据的导出，可能共享来源。按表名拆分 C 的记录后，以行内所有字段和值与 L 比较，忽略 JSON 键顺序。两侧均未发现缺行或多余行。这个结果只证明这批数据相符。

| 省略 single_mode_11_ 的表名 | 记录数 | 不匹配记录 |
|---|---:|---:|
| [facility_kind](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/single_mode_11_facility_kind.jsonl) | 6 | 0 |
| [facility_state](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/single_mode_11_facility_state.jsonl) | 49 | 0 |
| [facility_lv_up](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/single_mode_11_facility_lv_up.jsonl) | 43 | 0 |
| [planning](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/single_mode_11_planning.jsonl) | 20 | 0 |
| [gain_training_pt](https://github.com/xf8410/umamusume-island-ai/blob/1d906d974ba4f25e7e897c13286c540ad5766a1d/docs/evidence-cdn-20261215/single_mode_11_gain_training_pt.jsonl) | 40 | 0 |
| 合计 | 158 | 0 |

两服主表与 L 的 11 张专表共 678 行、4,769 个字段值均相符。熟练路线五种训练设施各有 8 条灵感记录。条件 2、3 的对应行目标均为 3601–3605，回合时期和说明文本更支持岛合宿与 URA 的解释。I 的耗券岛训练全领逻辑与 O 的 T56、71 不符。见[条件表](client-evidence.md)与[本局实录](run-2026-12-17.md)。

另按 E 的 769 条过线窗口逐条统计。常规训练来源 538 条、岛训 70 条进入 107 事件时机 6，比赛 52 条、塔克 39 条进入 107 时机 10。其余 70 条均进入 T41 的 108 时机 1，其中 T39 有 53 条、T40 有 17 条。样本未直接覆盖 T37、T38 过线或一次跨两条线。

## 对局结论与剩余疑点

| 编号 | 当前判断 | 仍有区分力的证据 |
|---|---|---|
| Q1 | O 的 T56、71 排除熟练速度 Lv5 使 3101 同格必全领，T67 普通速度同格三张均无标记 | 熟练 Lv5 的 360x 在同格有多张普通卡时实际领取。分开统计标记、对象、技能和属性 |
| Q2 | 用户指定未过线可留券，常规过线结算刷新至一张。O 的 T15 未建新设施仍见用券后补至一张 | 合宿延期、T65 赠券另计。无需专门取样 |
| Q3 | 海之家 Lv3 的 26 张非目标赛预览支持加算，评价加成 10% 时为 62，15% 时为 63 | T60 及以前实际自选赛，核对赛程、401 预览和 `400011105` 前后发展 Pt |
| Q4 | `809049032` 的 +20 按用户指定只持续至行动后下一游戏回合，目标赛占用该回合。实录本身不能证明持续期 | 与同训 +60 的叠算、外出各档效果另核。补非末槽和其他等级，一次落位无法区分权重 |
| Q5 | 五期大好评已有结果事件差值。即时灵感可能体现为属性 | 低评价、未封顶回复、灵感选卡及必发性。区分提交、结果、后续事件 |
| Q6 | O 的 38 张自由训练面板支持海之家 Lv1–3 最多五席。岛训标记可多于五训并集 | 全岛未建且持券、同类超编与分身样本。目标赛须结合赛程，不能只看 `3101.is_enable` |

对拍保留回合、动作、`event_id`、`story_id`、`play_timing` 和必要的前后差值。使用脱敏片段，不上传完整账号记录。

## 资产边界

引擎通用数据是 `cardDB.json`、`umaDB.json`、`events.json`、`text_data_dict.json`、`constants.json` 和 `manifest.json`。`ai_config.toml` 是通用配置，`island_config.toml` 是剧本配置。`island.json` 含建设与评价七表、设施效果及岛训与岛合宿基础效果两表，另有五项普通训练各五档、剧本上限和支援固有拆分记录。建仓时已逐字节核对六张通用表，与引擎子模块相同。通用配置相对引擎只调整首行说明、剧本选择器和样例训练员。七表取自本地日服归档，和台服归档、来源 L 逐字段对照，201 行、1,121 个字段值一致。设施效果 403 行与岛训及岛合宿效果 64 行也和两服归档逐字段相符。九表共 668 行。普通 Lv1 按 `single_mode_training_effect` 的剧本 11 成功行核对，高等级采用 P 的候选值。178 条固有拆分及解锁记录由卡表和两服 `support_card_unique_effect` 中相应字段整理。旧 `passive_effects` 段仅保留格式校验。运行不依赖数据库、抓包或个人路径。

[支援卡词条](../data/card_effects.json)取两服 `support_card_effect_table` 的常规词条和 `support_card_unique_effect` 的常驻词条与解锁等级。动态固有参数沿用通用卡表和已有剧本实现。日服三张卡的[补锚与插值](mechanism.md#4-岛训练岛合宿和灵感)单独说明。[赛历](../data/race_calendar.json)按 `single_mode_program.fan_set_id` 联查 `single_mode_fan_count` 第 1、3、4、9 名基础粉丝。两份资产均按 `shared/jp/tw` 逐行去重，复核命令见[验收说明](tests_overview.md)。

[S6 灵感池](../data/hints.json)按本仓普通卡筛选两服 `single_mode_hint_gain`、`skill_data` 和 `support_card_effect_table` 的必要数值。两服共有 466 张，日服另有 69 张。共 4,015 个技能组条目、535 个无条件属性组。卡片内的组号不重新编号。30098 只取无条件行。

历史目标赛奖励档（`target_races.json`，已移除）用本仓赛历的角色与游戏回合，关联 `single_mode_route`、`single_mode_route_race`、`single_mode_race_group`、`single_mode_program`、`race_instance`、`race`。只收录可确定唯一奖励属性数的目标赛，出道与公开赛为 3，G2/G3 为 4，G1 为 5。日服覆盖 1,187 / 1,190 个角色与回合组合，台服可确定的 1,029 项与之相符。当前报名与赛奖改用[通用前向规则](stubs.md)。
