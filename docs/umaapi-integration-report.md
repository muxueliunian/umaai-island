# umaai-island 接入 umaapi 技术审计报告

本页记录实现前的审计结论。当前接入方式和验收结果见 [island-bridge v1](umaapi-bridge.md)。

**适用范围**　台服 PC 2.18.6 · 无人岛 · 剧本 11 · `single_mode_pioneer` · Rust 客户端

**接入结论**　可以复用训练面板计算、建设规划和全程搜索。当前 `island_ai::decide_frame` 只能演示协议接线，**不能将它返回的动作交给客户端自动执行**。首要工作是从真实服务端状态还原一个能够继续推演的 `IslandGame`。

## 给接入开发者的摘要

| 接入问题 | 当前结论 | 建议 |
|---|---|---|
| 能否沿用 Matsuri 的会话包装方式 | Island 没有等价的 `OnlineSession`。通用帧缺少建设和粉丝，训练员直接返回下标 0 | 新增完整局面还原，调用 `IslandSearchTrainer` |
| 能否在同一个 Rust 进程加载两个剧本 | 两套同名同版本 path 依赖有锁文件冲突风险。共用一套引擎后又会共用静态数据单例 | 保留现有 Matsuri 桥，Island 优先考虑独立常驻子进程 |
| 台服未满级卡能否计算 | 核心支持，在线入口默认日服、当前突破档满级 | 明确切服，按卡槽传入真实等级 |
| 能否直接提交建设计划 | 计划有序，保留路线。满足一设施一次、合法升级和预算限制，允许部分提前提交 | 核对台服余款规则，必要时在搜索前过滤 |
| 事件和学技能如何路由 | 普通事件已有估值，台服选项映射未核实。没有技能购买动作 | 首版由 `baseline` 和 `skill_dp` 执行，并同步结果 |
| 性能是否足够 | 日服固定根 N32、24 线程，行动约 57–98 ms，单次规划约 288–368 ms | 有实时接入潜力，仍需测台服端到端延迟 |

**证据范围**　本文依据审计时两个本地工作区的源码、配置和数据。文内链接相对于 `umaai-island/docs/`。实测、调用方提供的历史结果和接入建议分别标注。未联合编译两剧本，未运行真实台服在线育成。建议尚未实施。

## 1. 工程、依赖与静态数据

### 1.1 工程边界

[工作区清单](../Cargo.toml) 使用 resolver 3、edition 2024、版本 0.1.0。[工具链](../rust-toolchain.toml) 固定 Rust 1.99.0，包含 rustfmt、clippy。`umaai_next/` 是独立 Git 子模块，排除在剧本 workspace 之外。

| 包目录 | 主要职责和入口 |
|---|---|
| [crates/island-core](../crates/island-core/src/lib.rs) | `IslandGame`、`IslandData`、`IslandTrainer`、`IslandSearchTrainer`、`Action` |
| [crates/island-ai](../crates/island-ai/src/lib.rs) | `decide_frame`、`final_example`，协议示例 |
| [crates/island-cli](../crates/island-cli/src/main.rs) | `island.exe`，含 `run_online` 和 `run_game` |
| [crates/island-tools](../crates/island-tools/Cargo.toml) | 实录对拍、固定决策根性能测试、基准 |
| [crates/island-sim](../crates/island-sim/Cargo.toml) | 离线模拟和计划对照 |
| [crates/island-launcher](../crates/island-launcher/Cargo.toml) | 启动器，产物名 `island-ai.exe` |

### 1.2 双仓共存的两个独立问题

两仓都通过本仓的 `umaai_next/crates/{umaai-core,umasim,umaai,umaai-cli}` 声明 path 依赖。审计时两个子模块的 [引擎清单](../umaai_next/Cargo.toml) 均为 0.1.0。逐字节比较前三个 crate 共 77 个文件，内容一致。两个目录的绝对路径不同。

1. **构建期。** 若两个剧本分别保留现有 path 来源，同名同版本包预计触发 `package collision in the lockfile`。Cargo 写锁文件时省略本地路径，见 [Cargo 源码 check_duplicate_pkgs_in_lockfile](https://doc.rust-lang.org/stable/nightly-rustc/src/cargo/core/resolver/mod.rs.html#1058-1078)。这里是依赖图判断，尚未在 umaapi 中联合构建。
2. **运行期。** 若统一为同一份 `umaai-core`，两剧本将共用 [data/mod.rs 的 GLOBAL、Data::init_from 和 same_source](../umaai_next/crates/umaai-core/src/data/mod.rs#L133)。`OnceLock<(String, Data)>` 同来源幂等，异来源报错，不覆盖。并发首次加载时只有一方成功安装。 [DirSource::key](../umaai_next/crates/umaai-core/src/data/source.rs#L97) 直接取路径显示字符串。两个宿主都传相同的相对路径 `data`，可能误复用先加载的数据。建议传规范化绝对路径。

Matsuri 的入口为 `umaai-matsuri/crates/matsuri-ai/src/session.rs::{OnlineSession,ensure_data}`。两仓通用数据逐字段比较如下。

| 通用表 | Island | Matsuri | 差异 |
|---|---:|---:|---|
| `cardDB.json` | 563 | 572 | 公共卡记录一致，覆盖范围不同 |
| `umaDB.json` | 270 | 276 | 部分公共衣装字段不同 |
| `text_data_dict.json` | 372 组 | 381 组 | 分组和内容均有差异 |
| `events.json` | 5 类 | 5 类 | 马娘、友人、系统事件不同 |
| `constants.json` | 17 个顶层字段 | 16 个 | Pt 系数、事件概率、无事件回合等不同 |

两个 `manifest.json` 相同，不能据此认定可共用数据。若必须同进程，先解决依赖来源，再单独验证通用表统一方案，或将数据改为实例注入。当前更小的改动是让两个进程各自加载本仓数据。

### 1.3 已有在线接口

[island-ai/src/lib.rs::decide_frame](../crates/island-ai/src/lib.rs#L72) 和 [game/restore/mod.rs::IslandGame::from_frame](../crates/island-core/src/game/restore/mod.rs#L26) 的签名如下。

```rust
pub fn decide_frame(
    frame_json: &str, params: &BaseParams, config: &IslandConfig,
    data: Arc<IslandData>, decision_seed: u64,
) -> Result<Value>

pub fn from_frame(
    status: &BaseStatus, params: &BaseParams, data: Arc<IslandData>,
) -> Result<(Self, Vec<FrameNote>)>

pub fn final_example(frame_json: &str, expected_scenario_id: u32) -> Result<Value>
```

[island-cli/src/main.rs::run_online](../crates/island-cli/src/main.rs#L70) 支持 `island.exe online --root <目录>`。存在 `.portable/PluginData/SendGameStatusPlugin/` 时监听 `thisTurn.json`、`game{id}_finalScore.json`，否则按回放目录读取 `game{id}_turn{n}.json` 等文件。stdout 逐行输出 JSON，单帧出错后继续。该命令只接受 `--root`，传给决策的种子固定为 0。仓内未发现 stdin JSONL 请求循环、HTTP、TCP 或命名管道推理服务。

**为什么不能直接执行它的输出。** `from_frame` 固定 `Stage::Train`，设置 `construction=None`、`fans=None`。[IslandTrainer::select_action](../crates/island-core/src/trainer.rs#L42) 在没有建设窗口和粉丝时直接返回 `Ok(0)`。[turn_actions](../crates/island-core/src/game/commands.rs#L232) 先枚举五训，普通日通常会选速训。强制赛日只有比赛候选，因此现有目标赛测试不能验证普通日的选择质量。

仅替换训练员也不够。[IslandGame::progress](../crates/island-core/src/game/mod.rs#L345) 会返回“缺少无人岛建设状态，通用帧不能续跑”，[Game::next](../crates/island-core/src/game/traits.rs#L49) 也会停止推进。

本次重建 Release 后，仓内 T33 样例的实际 [DecisionEnvelope](../umaai_next/crates/umaai/src/protocol/output.rs#L40) 如下。这里的下标指向本次候选列表，不能作为游戏指令号。

```json
{
  "type": "decision", "scenario": "island", "turn": 32,
  "decision_kind": "train", "action_index": 0, "score": 0.0,
  "candidate_scores": [null], "candidate_descriptions": ["目标比赛"],
  "candidate_n": 0, "scenario_extra": {"source": "demo", "warnings": 0}
}
```

## 2. 输入帧、状态还原和面板校验

### 2.1 在线通用帧

[protocol/base.rs](../umaai_next/crates/umaai/src/protocol/base.rs) 的 `parse_base_status` 读取顶层 `baseGame` 并反序列化为 `BaseStatus`。未知键被忽略。直接追加 `card_levels`、`friend_counts` 或 `pioneer_data_set` 不会自动生效。[实录协议](capture_schema.md) 是另一套格式。

以下为[仓内回放夹具](../tests/fixtures/replay/game1_turn32.json)的完整输入。它只有一张卡，用于测试解析和目标赛。实际接入应传六张卡。

```json
{
  "baseGame": {
    "scenarioId": 11, "umaId": 101901, "umaStar": 3, "turn": 32,
    "vital": 100, "maxVital": 100, "motivation": 3,
    "fiveStatus": [300,200,150,100,100],
    "fiveStatusLimit": [1200,1200,1200,1200,1200],
    "skillPt": 10, "skillScore": 0, "totalHints": 21,
    "trainLevelCount": [0,0,0,0,0], "failureRateBias": 0,
    "isIll": false, "isQieZhe": false, "isAiJiao": false,
    "zhongMaBlueCount": [1,0,0,0,0], "isRacing": false,
    "cardId": [302424], "lockedTrainingId": -1,
    "friendship_noncard_yayoi": 0, "friendship_noncard_reporter": 0,
    "friend_stage": 0, "friend_outgoingUsed": 0, "playing_state": 1
  }
}
```

**必填字段**按实际 JSON 大小写分组。

| 字段 | Rust 类型 | 口径 |
|---|---|---|
| `scenarioId`、`umaId` | `u32` | 11、完整衣装 ID |
| `turn` | `i32` | 0–77。游戏回合 T = turn + 1。实录、面板和动作映射均用 T1–78 |
| `vital`、`maxVital`、`motivation` | `i32` | 当前体力、上限、干劲 1–5 |
| `fiveStatus`、`fiveStatusLimit` | `[i32;5]` | 速耐力根智，当前值和上限均取未折半原值 |
| `skillPt`、`skillScore`、`totalHints` | `i32` | 剩余技能 Pt、已学技能分、总灵感等级 |
| `trainLevelCount` | `[i32;5]` | 普通训练成功累计计数，保留除以 4 的余数 |
| `failureRateBias` | `i32` | 通用帧按正负号映射练习下手、练习上手。现行 v1 按 [角色状态 ID 分组还原](umaapi-bridge.md)，离线面板接受[两组偏移之和](capture_schema.md) |
| `isIll`、`isQieZhe`、`isAiJiao`、`isRacing` | `bool` | 疾病、切者、爱娇、必赛。疾病布尔值无法还原具体病种 |
| `zhongMaBlueCount` | `[i32;5]` | 各属性蓝星总数，缺键报错，显式零数组能解析 |
| `cardId` | `Vec<u32>` | 逐槽 `card_id × 10 + lb`，lb 为 0–4 |
| `friendship_noncard_yayoi`、`friendship_noncard_reporter` | `i32` | 理事长、记者牵绊，当前还原未使用 |
| `friend_stage`、`friend_outgoingUsed` | `i32` | 0 未点击、1 已点击未解锁、2 已解锁、其他离开。已用外出按前 0–5 段处理 |
| `lockedTrainingId`、`playing_state` | `i32` | 当前只接受 −1 和 1，且 `isAfterTraining` 必须为 false |

**可选字段**及缺省值如下。

| 字段 | 类型和缺省 |
|---|---|
| `umaStar`、`ptScoreRate` | `u32`、`f32`，均为 0 |
| `isXiaoQie`、`isRefreshMind`、`isAfterTraining`、`isFullGame` | `bool`，false |
| `PositiveThinkingCount`、`LuckyCount`、`skillPtSpent` | `i32`，0 |
| `raceHistory`、`keyEvents`、`inheritGains` | `Vec<i32>`，空数组 |
| `persons`、`personDistribution` | `Vec<BasePersonStatus>`、`Vec<Vec<i32>>`，空数组 |
| `story`、`source`、`single_mode_chara_id` | `Option<StoryStatus>`、`Option<String>`、`Option<u64>`，None |

`persons` 每项的 `personType:u32`、`charaId:u32`、`friendship:i32`、`isHint:bool` 均可缺省。通用还原按槽复制卡面牵绊和普通分布，未完整恢复人员身份、灵感、额外 PJ 和海之家。[StoryStatus](../umaai_next/crates/umaai/src/protocol/story.rs) 使用 PascalCase，必填 `Id:u32`，可选 `Name`、`TriggerName`、`Choices`。每组选项取首项的成功和失败数值。十个 Values 槽依次为五维、技能 Pt、灵感、体力、牵绊、干劲。

宿主还要提供 `BaseParams<'a>`，其中 `extra_count:[i32;6]` 来自配置或真实继承资料，`race_grades:&'a [i32]` 使用 72 日自选赛等级表，0 禁赛、1–4 从 G1 至公开赛。当前 CLI 固定 `friend_chara_id:u32=9049` 和 `friend_first_event:i32=809049001`。

原值 x 超过 1200 时，显示值为 `1200 + floor((x−1200)/2)`，仅凭显示值无法恢复奇偶性。[IslandGame::ordinary_level](../crates/island-core/src/game/mod.rs#L406) 取 `min(5, 1 + floor(count/4) + review_levels)`，合宿及 URA 固定 Lv5。面板复算用有效等级换算 `(Lv−1)×4` 并清零评价增益，这种转换丢失升级余数。

### 2.2 台服卡组和跨回合状态

[IslandGame::newgame、use_taiwan_training、set_card_levels、configure](../crates/island-core/src/game/mod.rs#L151) 已经支持建局和配置。按 [Audit::capture](../crates/island-tools/src/audit.rs#L86) 的做法，建局后先切台服，再设六卡实际等级。调用 `configure` 会覆盖已学技能和塔克选择，应在注入实际技能数之前完成。切服必须早于登记赛果、分支或报名。

| 状态 | 已有实现 | 桥接层建议 |
|---|---|---|
| 卡等级 | `set_card_levels(&mut self, levels:[u8;6]) -> Result<()>`。必须六卡、尚未报名，越界报错 | 每局必填，读档重新取值。只补等级接线成本低 |
| 106 型固有 | `friend_counts:[u8;6]`，各槽 0–5。30091、30112 解锁后，自身发光且成功才累计，耗券岛训练不应用也不累计 | 按实际结果逐回合维护，相关卡层数未知时停用自动提交 |
| 岛训券 | `tickets:u8`，0–3。新建设节点结算刷新为 1，T37–40 延至 T41，T65 加 2 封顶 3，T73 清空 | 每帧以实有库存为准，不从发展 Pt 单独推算 |
| 站位及灵感 | 五训加海之家六格。耗券岛训练按卡槽去重，屋外优先 | 每帧传真实卡槽、额外 PJ 和标记，室内外分开 |
| 已学技能 | `LearnedSkills::new(speed, acceleration, recovery)`，均为 `u16`。116 型固有按三类实际已学数生效 | 学技能后调用 `set_learned_skills`，不把灵感计入 |
| 继承 | `blue_count:[i32;5]` 取帧，`extra_count:[i32;6]` 为五维加 Pt。配置默认分别为 [15,3,0,0,0] 和 [0,30,0,0,30,30] | 局级保存，T31、T55 前注意未知蓝星会改变未来继承 |
| 设施与计划 | `ConstructionView` 可读档位、预算、发展 Pt、库存、六设施、锁定计划、已结算进度线、上次评价 | 按真实局面恢复。只读快照缺累计定价和待发奖励，不能直接续跑 |
| 粉丝及赛果 | 完整局维护累计粉丝、名次、等级和目标分支。通用帧仅有底座参赛掩码 | 每帧同步累计粉丝并保留结构化历史 |
| 塔克临时效果 | 剧本内部维护当前及下一回合擅长率、事件队列和外出进度 | 恢复实际事件结果，不能只传已用外出次数 |

**支援卡等级。** [SupportCard::new](../umaai_next/crates/umasim/src/game/support_card.rs#L208) 拆出卡号和突破档。[data/cards.rs::resolve](../crates/island-core/src/data/cards.rs#L163) 缺等级时取当前档满级，R、SR、SSR 的零突等级上限为 20、25、30，每突增加 5，最低 1。等级影响词条、固有门槛、部分塔克奖励、赛后与粉丝加成，初始属性和部分出现概率仍按突破档近似。[actual_levels_are_required_to_reproduce_underlevelled_panels](../crates/island-tools/src/audit/tests.rs#L84) 已验证省略等级会造成误差。

**无塔克。** [Construction::from_deck](../crates/island-core/src/game/construction/mod.rs#L99) 遍历卡组，按卡表 `chara_id == 9049` 识别。重复或未知塔克卡报错。未编入时跳过塔克外出、临时效果和专属奖励。完整前向模拟支持无塔克，通用在线帧没有建设状态。[initialize_roster 和 add_project_members](../crates/island-core/src/game/roster.rs#L204) 没有场景 NPC 113 的专用身份转换，不能直接将其当作编入塔克或额外 PJ。

| 编入 | 档位 | 五期预算 |
|---|---:|---|
| 无塔克 | 0 | 300 / 300 / 400 / 400 / 600 |
| R 10128 | 1 | 300 / 400 / 500 / 500 / 700 |
| SSR 30257 零至二突 | 2 | 300 / 400 / 500 / 500 / 700 |
| SSR 30257 三至四突 | 3 | 400 / 500 / 600 / 600 / 800 |

**团体卡。** 外部 `support_card_type == 3` 对应底座 `card_type == 6` 的 `TeamCard`，内部 3 是根性。[BasePerson::try_from](../umaai_next/crates/umasim/src/game/base/person.rs) 与 [Game::has_group_buff](../crates/island-core/src/game/traits.rs#L148) 使用统一团体状态。面板复算时有团体卡必须明确提供 `group_buff_active:bool`，无团体传 true 或有团体缺值都会报错。通用帧会忽略该字段，可能静默低估。[30137 回归样例](../crates/island-core/src/game/training/panel.rs#L346) 中激活后发展 Pt 从 66 变为 79。多团体独立情热与未来触发尚未完整实现。

相关机制见 [SupportHistory::friend_counts 和 after_friend_training](../crates/island-core/src/game/training/history.rs)、[动态固有 resolve](../crates/island-core/src/game/training/support/unique.rs)、[Construction::begin、end、settle](../crates/island-core/src/game/construction/mod.rs)、[LearnedSkills](../crates/island-core/src/config/inputs.rs)、[InheritInfo](../umaai_next/crates/umasim/src/game/inherit.rs)。

### 2.3 读档、重复帧与学技能

- [BaseStatus::apply_key_events](../umaai_next/crates/umaai/src/protocol/base.rs) 利用 809049001 修正塔克初遇，支援卡连续事件按归属和段号计入 8001–8003，其他按实际 ID 入账。缺失时不报错，但未来剧情可能重复。明显缺少跨回合信息时，当前入口没有可靠的保守续搜机制。
- `raceHistory` 每项必须满足 `0 <= t < turn`，否则整帧报错。空数组可通过，不能恢复比赛名次、粉丝或条件目标。显式蓝星全零也可通过。缺失 `isAfterTraining` 会当作行动前，客户端应独立核实当前节点。
- `decide_frame` 每帧重建。[channel.rs::read_and_push](../umaai_next/crates/umaai/src/protocol/channel.rs#L562) 只在文件监听层按文件名和内容抑制重复，没有协议提交幂等保证。应按局号、回合、阶段和服务端状态区分请求，记录执行确认。T3 规划和训练必须分开处理。
- `BaseStatus::apply_to_uma` 取 `skillPt + skillPtSpent`。若购买前 1500、花费 1000，帧应传剩余 500 和累计支出 1000。[Uma::total_pt、score_parts](../umaai_next/crates/umasim/src/game/uma.rs#L219) 还计入灵感折算和独立的 `skillScore`。外部购买后既回加完整支出又计入完整已购技能评分可能重复计分。接入前需核对 T25、T49 购买前后评分及 116 型固有。

### 2.4 实时面板偏差校验

目前没有在线 `verify_training` 开关。核心提供三个可复用方法，见 [panel.rs](../crates/island-core/src/game/training/panel.rs#L200) 与 [training/mod.rs](../crates/island-core/src/game/training/mod.rs#L141)。

```rust
pub fn validate_panel_input(&self, input: &PanelInput) -> Result<()>
pub fn panel_preview(&self, input: &PanelInput, command_id: u16) -> Result<TrainingPreview>
pub fn training_preview(&self, action: &Action) -> Result<TrainingPreview>
```

`panel_preview` 在有建设状态的局面副本上复算，不修改主局、推进回合或验证完整报名资格。`training_preview` 对当前可运行局面检查行动准入。以下为输入类型的字段摘要。

```rust
pub struct PanelInput {
    pub turn: u8, pub five_status: [i32; 5], pub five_status_limit: [i32; 5],
    pub vital: i32, pub max_vital: i32, pub motivation: i32, pub fans: u32,
    pub facilities: [u16; 6], pub tickets: u8,
    pub last_result: Option<(u8, u8)>, pub context: PanelContext,
}
pub struct PanelContext {
    pub training_levels: [u8; 5], pub bonds: [u8; 6],
    pub friend_counts: [u8; 6], pub learned_skills: [u16; 3],
    pub trainer_bias: i8, pub group_buff_active: Option<bool>,
    pub hints: [bool; 6], pub seats: [PanelSeat; 6],
}
pub struct PanelSeat {
    pub cards: Vec<usize>, pub pj: u8,
}
```

`seats` 按速耐力根智、海之家排列。每格最多五人，卡槽 0–5，同格不得重复，跨格允许分身。海之家未建必须为空。PJ 排除理事长和记者。训练等级为已含评价增益的有效 Lv1–5，合宿全 5。上次评价为期次和档位，1 好评、2 大好评，首次评价前为空。

| 服务端观测 | `TrainingPreview` 的比较值 |
|---|---|
| 五维展示增量和技能 Pt | 逐项 `lower[i] + upper[i]`，i 为 0–5 |
| 成功体力变化 | `vitality:i32`，保留符号，未按体力上限截断 |
| 失败率 | `failure_rate:u8`，0–100 |
| 成功发展 Pt | `development:u16` |
| 内部写回增量 | `raw_gain:[i32;6]`，不能与折半后的显示增量混用 |

建议先按实录协议复算，再将完整搜索局面的 `training_preview` 与相同观测比较，分别定位公式偏差和状态还原偏差。服务端预览只作校验，不作为预测收益输入。

## 3. 决策范围、动作与路由

### 3.1 回合行动

[Action 和 Action::command_id](../crates/island-core/src/game/action.rs#L13) 的完整变体如下。

```rust
pub enum Action {
    Plan(BuildPlan), Train(u8), IslandTrain, Rest, Outing,
    TuckerOuting, CampOuting, Clinic, Race, TargetRace, FinalRace,
}
```

`command_id(&self, turn:u8) -> Result<Option<u16>>` 接受一基 T。下表列出原生映射，实际可选性还受当天赛程、库存和主页限制。

| 动作 | 指令 | 准入条件或说明 |
|---|---|---|
| `Train(0..=4)` | 101、105、102、103、106 | 普通日按速、耐、力、根、智 |
| 同一组 `Train` | 3601–3605 | T37–40、61–64、73–78，必赛日优先比赛 |
| `IslandTrain` | 3101 | T3–72 非合宿日，持券且主页允许 |
| `Rest` / `Outing` | 701 / 301 | 非合宿日 |
| `TuckerOuting` | 390 | 只支持 10128、30257，须已解锁且有剩余段数 |
| `CampOuting` | 3606 | 替换普通休息与外出，未定义 304 |
| `Clinic` | 801 | 有病且不在夏合宿 |
| `Race` / `TargetRace` / `FinalRace` | 401 | 自选或区间义务赛、固定目标赛、URA |
| `Plan(BuildPlan)` | None | 独立提交计划，不消耗当日训练行动 |

[HomeCommands::new、set_home_commands、admits](../crates/island-core/src/game/commands.rs) 可接收启用、禁用指令及 `special_home_id`。禁用优先，特殊主页 1、2、7、8 禁 3101，换日自动清除。赛程与主页冲突导致零候选时报错。现有 JSON 入口未接线。应直接使用动作类型，不能反向解析中文候选描述。

### 3.2 比赛

[game/racing/mod.rs](../crates/island-core/src/game/racing/mod.rs#L454) 的 `race_schedule` 先检查目标赛，之后才判断自选或区间义务。即使 3101 和 401 同时亮起，已经识别为目标日就只允许目标赛。T31 取决于衣装和分支，例如 [Schedule::current 的测试](../crates/island-core/src/game/schedule.rs) 包含 102902 的 T31。URA 强制日是 T74、76、78。通用帧仅使用底座赛历，`isRacing=true` 与其冲突时报错，false 也不会取消已知目标。

三个比赛动作均不携带节目 ID 或等级。自选赛只作为一个动作搜索。[optional_entry](../crates/island-core/src/game/racing/mod.rs#L476) 选合格项中最小的 `(grade,id)`，[target_entry](../crates/island-core/src/game/racing/mod.rs#L582) 取首个满足条件的目标。建议桥接层返回与模拟报名一致的节目 ID，提交前再次核对。

| 接口 | 作用 |
|---|---|
| `optional_races() -> Result<Vec<RaceProgram>>` | 查询当日合格自选赛 |
| `target_programs() -> Result<Vec<(u32,u16)>>` | 节目 ID 与最差允许名次，0 为只要求出赛 |
| `program(id:u32) -> Result<RaceProgram>` | 查比赛主表，含原始等级、粉丝门槛、场地、距离等 |
| `set_race_entries(day, ids)` | 限定当日自选赛，空表关闭自选 |
| `set_target_branch(day, program)`、`set_target_race_grade(day, grade)` | 在已有目标中指定分支或档位 |
| `set_race_aptitudes`、`set_race_filter` | 同步真实适性和最低报名要求 |

[RaceProgram::tier](../crates/island-core/src/game/racing/calendar.rs#L38) 将主表等级 100、200、300、400/700 映射到自选档位 1、2、3、4。报名接口需要有效的行动前局面。不能用这些接口自由改写目标任务表。

### 3.3 五期设施规划

[pst=35 对应的阶段需要新增路由](../crates/island-core/src/game/restore/mod.rs#L26)。当前传 `playing_state=35` 会被拒，填 1 又只会进入行动阶段。[Stage::Plan](../crates/island-core/src/game/stage.rs#L83) 内部编号 3。首期在 T3 行动前，后四期在 T12、24、36、48 行动和评价之后。T60 只有最终评价。完整局面通过 `Game::list_actions` 和 `Trainer::select_action` 选择 `Action::Plan(BuildPlan)`。

[`BuildPlan::targets(&self) -> &[u16]`](../crates/island-core/src/game/construction/plan.rs#L62) 返回 1–6 个有序的完整目标状态 ID。按位置从 1 分配优先级，设施号可取目标 ID 整除 100，再结合 [Facilities::slot、upgrades、cost](../crates/island-core/src/data/facility.rs#L41) 校验。例如 `[10131,10232]` 表示先提交速度本能 Lv3，再提交耐力熟练 Lv3。五训设施在 Lv3 分叉，后续保留路线，海之家无分叉。建设按累计费用结算计划前缀，不得重排。等价计划只保留前半和满额两次建成状态相同的一种代表顺序。

| 约束 | 引擎生成及提交时保证 |
|---|---|
| 每设施最多选一次 | 是，选后删除该槽全部可选边 |
| 都是直接升级 | 是，从当前状态的升级图查边 |
| 总费用不超过预算 | 是，逐项检查扣减 |
| 不能再买任何未选设施的某条边 | **否**，仅当某未选设施所有路线都付得起，才强制继续 |

[BuildPlan::price 和 PlanOptions::required_slot](../crates/island-core/src/game/construction/plan.rs#L159) 负责完整校验。`BuildPlan::ordered` 单独调用只检查长度和非零，`from_priorities` 还检查优先级连续且不重复。

**明确反例。** [early_submission_keeps_affordable_extensions_and_both_routes](../crates/island-core/src/game/construction/plan.rs#L673) 的初态为 `[10120,10220,10352,10452,10552,10630]`，预算 300。只选 `[10131]` 花 200，余 100 仍能追加 `10232`。两种计划都合法。[机制记录](mechanism.md#L25) 的依据来自日服提前提交提示。台服能否提交需独立确认。若协议要求无可追加项，应在搜索前排除不满足条件的候选，不能选完后擅自补项。

### 3.4 事件、技能、续关和里程碑

[IslandTrainer::select_event_choice](../crates/island-core/src/trainer.rs#L69) 接受 `&IslandGame`、`&EventData`、`&[Vec<EventChoice>]` 和 `&mut StdRng`，返回 `Result<usize>`，表示外层选项的零基下标。内层是结果分支。[Board::event](../crates/island-core/src/value/events.rs#L12) 按权重估值。搜索训练员委托基策。实录的 `tucker_event.choice` 从 1 开始，二者都不能直接当作线上选项 ID。

[塔克专属事件](../crates/island-core/src/game/events/tucker.rs) 包含解锁 809049004、新年 809049021。内部合成事件可只有一个选项。[TuckerChoices](../crates/island-core/src/config/inputs.rs#L9) 默认 `recover_on_unlock=false`、`recover_on_third=false`，五段 `gain_development` 全为 true。未发现台服 2.18.6 全事件选项组顺序核对。没有统一的未知 ID → Skip 在线接口。帧内事件数值转换失败可记录 `FrameNote::EventSkipped`，成功会入队，示例入口不会输出选项决定。

建议首版交给 `baseline` 处理事件、续关和里程碑交互，`skill_dp` 处理局中及局后学习。引擎内部仍会推进 CheckPoint、Review 和事件奖励，必须按服务端已结算结果同步，防止重复发奖。

## 4. 台服 2.18.6 数据与粉丝线

### 4.1 服别和资产边界

[客户端证据](client-evidence.md) 记载目标版本以日服为主，台服来源为 PC 2.18.6 类型声明和 2026-11-21 主表，日服来源为 2.32.5 与 2026-11-23 主表。主表归档和实录时间不同。[近似清单](stubs.md) 记录两服九张剧本专表共 668 行逐字段一致，仍需核对运行时触发条件。

| 数据 | 日服 | 台服 | 读取位置 |
|---|---:|---:|---|
| 卡片词条及解锁 | 563 | 489 | [cards.rs::catalog](../crates/island-core/src/data/cards.rs#L146) |
| 普通卡灵感池 | 535 | 466 | [hints.rs::TABLES](../crates/island-core/src/data/hints.rs) |
| 赛历适性衣装 / 赛事 | 270 / 1118 | 224 / 1097 | [calendar.rs::calendar](../crates/island-core/src/game/racing/calendar.rs#L156) |
| 目标赛衣装映射 | 274 | 224 | [goals.rs::route](../crates/island-core/src/game/racing/goals.rs#L57) |

这些分服表由 `include_str!` 编译嵌入，更新时需要重新构建。通用表从数据根加载，[IslandData::load](../crates/island-core/src/data.rs#L70) 读取剧本资产。未发现可替代外部技能购买器的台服完整学习数据库。

[导出脚本 read_region](../scripts/export_card_effects.py#L142) 只检查主表与仓内卡表交集。台服表少 74 张不能直接解释成台服漏收 74 张实装卡，也不能证明收录完整。切服后缺卡、缺目标衣装会报错。若忘记切服，可能静默套用日服解锁规则。[卡表测试](../crates/island-core/src/data/cards/tests.rs#L9) 和近似清单记录 23 张卡共 46 档的常驻固有效果差异。

### 4.2 赛果误差怎样影响决策

[project_entry](../crates/island-core/src/game/racing/mod.rs#L647) 将目标赛和 URA 按头名处理。自选及义务赛取场地与距离中较低的适性，B 以上含 B、C、D、E 及以下分别估为第 1、3、4、9 名。新增粉丝为 `floor(预计名次基础粉丝 × (100 + 卡组加成百分数) × 105 / 10000)`。1.05 是固定近似值。`race_fans_preview` 不检查实际报名资格。

误差会改变 `permits`、`target_entry`、`Races::check_deadline`、`fan_shortfall`、[Board::race](../crates/island-core/src/value/events.rs#L146)、30086 固有和 [D-ARC 门控](../crates/island-core/src/search/luck.rs#L170)。[search_score](../crates/island-core/src/search/game.rs#L28) 将育成失败计为 −50,000。未知粉丝会放行部分条件，`Deadline::Special` 暂按通过处理。

例如门槛 60,000，当前 41,000，预测下一场增加 22,000，实际增加 13,000，模拟认为达标，现实仍差 6,000。若这是最后的补赛窗口，误差会改变行动选择。仅凭平均误差无法推断误决策率。

[set_fan_count(day:u8, fans:u32)](../crates/island-core/src/game/mod.rs#L249) 只接受完整行动前局面，不能低于最近已登记赛后的累计粉丝。因此不要把推演分支当真实主局，再试图用较低实值覆盖。建议每帧从服务端真实累计值开始搜索。目标及粉丝门槛由内嵌赛历和 [fan_requirement](../crates/island-core/src/game/racing/goals.rs#L93) 提供，可约束已知分支，未提供任意整表替换接口。

## 5. 搜索配置、性能与确定性

### 5.1 搜索入口与预算

完整局面使用 [IslandSearchTrainer::new、shortlist、choose、select_action](../crates/island-core/src/search.rs#L96)。`select_action(&self, game:&IslandGame, actions:&[Action], rng:&mut StdRng) -> Result<usize>` 返回原动作表下标。强制单候选直接取 0。零预算应由宿主改调基策。

[search_example](../crates/island-core/src/search.rs#L322) 返回 `best_action`、`best_idx`、`candidate_n`、`candidate_means`。它要求 Race 和零截断深度，使用默认剧本配置、传入的精搜预算，关闭 D-ARC。未进入精搜的候选统计置零。调试时可用 [ObservedSearch::sample_root](../crates/island-core/src/search/observation.rs#L183) 获取含粗筛和精搜结果的 `RootSample`。

[ai_config.toml](../data/ai_config.toml) 提供基础种子 42、继承和赛程预设。无人岛实际预算读取 [island_config.toml](../data/island_config.toml)，同名工作目录配置可覆盖默认值。以下是审计时的配置节选。

```toml
min_race_aptitude = 6
[search]
search_n = 32
plan_coarse_n = 16
plan_coarse_keep = 24
darc_enabled = false
[search.risk]
alpha = 0.15
lambda_max = 0.35
min_turn = 12
```

自选赛默认最低 B。技能 Pt 偏好默认继承 1.0。RACE 推演至终局，`max_depth=0`。建设候选超过 K=24 时，估值保留至多 48 项，每项粗搜 16 次，再保留 24 项按原顺序精搜 32 次。默认最多 1536 次推演。候选不超过 K 时跳过粗筛。[RACE 首轮](../umaai_next/crates/umasim/src/search/flat_search/race.rs#L80) 使用 min(64,N)，N32 时无需后续轮次淘汰。

### 5.2 Release 固定决策根实测

Windows，Intel Core i7-12800HX，仓内已有 Release `island-tools.exe`，`default_tucker` 日服模拟，seed 1，24 个 Rayon 线程，N32，关闭 D-ARC。每个决策根重复 5 次，表中为墙钟中位数。

| 节点 | 游戏回合 | 原始候选数 | 中位耗时 |
|---|---:|---:|---:|
| 行动 | T5 | 7 | 80.13 ms |
| 行动 | T32 | 9 | 97.97 ms |
| 行动 | T65 | 9 | 56.78 ms |
| 第一期计划 | T3 | 70 | 287.78 ms |
| 第二期计划 | T12 | 50 | 362.71 ms |
| 第三期计划 | T24 | 185 | 321.43 ms |
| 第四期计划 | T36 | 155 | 368.04 ms |
| 第五期计划 | T48 | 84 | 308.02 ms |

[FixedRoot::reach](../crates/island-tools/src/profile/mod.rs#L101) 沿基策到达指定局面，[root::measure](../crates/island-tools/src/profile/root.rs#L156) 重复测量。计时只覆盖搜索选择，排除建局、枚举、训练员装配、IPC 和网络。以下命令在 Island 仓根执行，示例复测两个决策根。

```powershell
$env:RAYON_NUM_THREADS = '24'
./target/release/island-tools.exe profile-root --profile default_tucker --seed 1 --no-darc --turn 32 --stage train --search-n 32 --repeat 5
./target/release/island-tools.exe profile-root --profile default_tucker --seed 1 --no-darc --turn 24 --stage plan --search-n 32 --repeat 5
```

### 5.3 确定性和并行

[umasim::search::par::map_range](../umaai_next/crates/umasim/src/search/par.rs) 默认用 Rayon 做局内并行，RACE 按样本顺序收集结果。启动前设置 `RAYON_NUM_THREADS` 可限制并行度，`bench --threads` 控制多局并行。T32 行动与 T24 规划各用 1、24 线程复测，移除计时字段后，其余结果一致。

同版本、平台、数据、完整局面、候选顺序、随机流位置和历史相同时可复现。仅相同 seed 无法保证跨版本或不同历史严格一致。[History::finish 和 Session::prior](../crates/island-core/src/search/luck.rs) 在启用 D-ARC 后维护局内历史，同回合同决策面可重新搜索，不能替代客户端防重复提交。建议首版关闭 D-ARC。

## 6. 自动提交边界与接入验收

### 6.1 建议遇到以下情况停止自动提交

| 情况 | 处理方式 |
|---|---|
| 返回 `scenario_extra.source=demo` 或无法确认决策来源 | 只记录，不执行。不要单独用零样本判断，强制单候选也可能跳过搜索 |
| 局号、回合、阶段不匹配，已行动或锁定训练 | 重新读取服务端状态，禁止用旧结果补发 |
| 缺卡、衣装、真实等级、建设状态、库存或关键位置 | 停止当前动作，列出缺失字段 |
| 相关 106 叠层未知、团体状态未知、多团体独立状态无法表示 | 转人工或外部策略，避免将未知值当作确认的零 |
| 面板复算与实测不一致 | 按指令和字段报告差异，拦截该帧 |
| 必赛与主页冲突、节目不可报名、目标分支或粉丝线不明 | 复核服务端任务及可报名单，禁止自行改选训练 |
| 建设计划不满足台服校验 | 在搜索前过滤非法候选，无合法项时退出 |
| 事件选项组未核对、续关或技能购买 | 交由外部处理，等待状态同步 |

[已知近似清单](stubs.md) 还包括 30148 的 117 型总等级固有及类型 ≥24 可能只使用基础效果，30160、30188 多位置，110 型人数口径，其他友人，塔克三突未满 Lv41、低等级及事件概率，低档评价、链接奖励、重伤分布、额外 PJ 和灵感生成、四种以上友情设施及部分上限分段。当前策略权重主要经日服模拟校准，单帧吻合不能证明未来分支可靠。

### 6.2 建议的最小接入范围

```text
umaapi
├─ 剧本 15 → 保留现有 Matsuri 桥
├─ 剧本 11 → 独立常驻 island-bridge 进程（拟新增）
│            ├─ 加载 Island 数据，切台服，设置实际等级
│            ├─ 从服务端事实还原完整 Train 或 Plan 局面
│            ├─ 校验面板、主页指令、报名及计划条件
│            └─ 搜索并返回结构化动作、节目 ID 或有序目标
└─ baseline / skill_dp → 事件、续关、里程碑、技能购买
```

1. **补齐还原。** 在 [game/restore](../crates/island-core/src/game/restore/mod.rs) 内新增强类型剧本输入和校验。阶段、建设、赛事、叠层、海之家、塔克和策略流是 [IslandGame 的私有状态](../crates/island-core/src/game/mod.rs#L96)，仅靠外部 setter 无法任意恢复。复用现有规则，避免再次发放已结算奖励。
2. **桥接两个节点。** 可考虑 stdin/stdout JSONL 及 `init`、`decide_train`、`decide_plan`、`reset`。这些名称均为提议。客户端保管真实历史和执行确认，子进程只返回建议。按局号、回合、阶段关联响应，服务端状态变化后丢弃旧响应。
3. **先回放再执行。** 复用原始局包，逐帧确认面板、合法候选、目标赛和计划均符合服务端状态。覆盖 T3 双节点，T12/24/36/48 评价后规划，T25/49 学技能，T31/55 继承，T37–41 延期建设，T60 最后评价，T61–65 合宿与赠券，T72 最后普通用券日，T73 清券及 T74/76/78 必赛。追加未满级、无塔克 NPC 113、团体、106 型、断线续局、重复请求和粉丝临界用例。

### 6.3 已验证与待验证

| 来源 | 结果 |
|---|---|
| 调用方既有实录 | 台服 6 局、2124 个训练面板零误差。新增粉丝平均误差约 1920、最大约 34815。本次未重新运行该批原始局包 |
| 本次仓内 `captures_2c` 复验 | 58 个面板，跳过 1 帧，五维、技能 Pt、体力、失败率、发展 Pt 全部吻合。3 场赛果粉丝 MAE 1381.33，最大 2160 |
| 本次 CLI 回放 | 旧二进制无法识别 `house_upgrade_weight`。按当前源码重建 Release 后，异剧本帧按预期拒绝，T33 返回示例目标比赛，终局帧接受，`deslop-please` 通过 |
| 尚待验证 | 双仓联合构建、真实台服可续搜局面、六局决策级回放、事件组映射、NPC 113、规划余款规则和在线端到端延迟 |

复验命令按顺序在 Island 仓根执行。

```powershell
cargo run --release --offline --locked -p island-cli -- online --root tests/fixtures/replay
./target/release/island-tools.exe audit-capture --input crates/island-tools/tests/captures_2c
./target/check-tools/bin/deslop-please.exe --lang rust
```

**上线判断**　现有证据足以支持开发和只读回放。启用自动提交前，至少应证明真实行动与规划局面都能续搜、选择与服务端合法集合一致、同一节点不会重复提交，且历史缺失或校验失败能安全退出。
