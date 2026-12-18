# 模拟器分项验收

> 历史记录。以下接口、命令与结果对应当时版本。当前请查[前向验收](tests_overview.md)与[近似清单](stubs.md)。

2026-12-18 · 适用于编入塔克的无人岛局面。P1 至 P4 按顺序验收。确定的支援卡效果参与计算，塔克重复事件采用指定的可调概率。通用剧情与最终赛果由调用方提供。

同一局从登场前连续推进至结局的结果见 [P5 单独验收](p5-validation.md)。下面保留 P1 至 P4 当时的分项测试与输入契约。

## 验收结果

| 阶段 | 离线 Release 回归 | 核对范围 |
|---|---|---|
| P1 支援卡 | 42 项 | 满破卡表的单一训练条件扫描、两服解锁、建局牵绊、粉丝与友情层数、面板失败率、训练实录和外部算例 |
| P2 塔克 | 22 项 | 26 次解锁机会、39 次合格同训、封顶、输入冲突、失败重试及百分骰的 10,000 种组合 |
| P3 通用事件 | 核心 106 项，手动入口 5 项 | 登场、新年、继承、连续事件、行动实结、选项、次数、互斥、顺序和重复结算 |
| P4 比赛 | 核心 175 项，手动入口 9 项 | 两服赛历与目标、报名资格、限期、名次、失败、粉丝、14 场赛事及前序回归 |

各阶段的筛选范围有交集，不能相加。每阶段均执行格式只读检查、离线 Clippy 和 `deslop-please`。没有运行 AI 决策、搜索、配对实验或 GA。S6 的整局和搜索结果只描述当时版本。下面的复现命令不启动训练员搜索。

## 实录能核对什么

- **训练与固有。** [逐卡测试](../crates/island-core/src/game/training/support/tests.rs)用日服满破面板、已知粉丝数、没有友情闪彩的同一位置检查 563 张卡。只有 30148 在这组条件下报错。它不覆盖所有卡片的实际出场、特殊落位、所有技能条件或友情状态。卡号与中止条件见[支援卡清单](simulator-audit.md)。
- **塔克。** [三局样本](../tests/fixtures/tucker.json)按实际参训及成功筛选，首遇不计入重复机会。日服 5/8，台服短局 4/8，台服完整局 13/23。22 次命中中 21 次干劲已满，唯一未满的是台服短局 T16 的 4→4。40% 触发后再以 10% 升干劲，在模型中每次机会的联合命中率是 4%。穷举给出 400/10,000，不能拿它估计服务器概率。
- **通用事件。** 三局提取了 126 条编号、事件类别、时点与选项数。这些字段校验已知记录，表中没有每种选择的完整奖励和发生概率。T1 角色先发 120 技能 Pt，后续开场剧情不得再发。T14 两局短样本的塔克独立事件均选 2，力量 +6、体力 +16。完整局 T25 先回体 20，再结算塔克新年。T31 和 T55 的上限按引擎原值分别增加 `[10,12,4,0,6]`、`[6,6,4,0,4]`，灵感净增 14 和 13 级，中距和先行依次升至 S。T67 按实录体力 −10 和干劲 −1 结算。
- **赛事。** [台服 13 场和日服自选赛](../tests/fixtures/race_results.json)逐场恢复比赛前字段，独立断言入账结果。台服 10 场固定目标和 3 场 URA 均获胜，首笔技能 Pt 合计 782，八场发展 Pt 合计 495，最后粉丝 257,872。T44 赛奖后先结算角色根性 +10，发展 Pt 由 578 增至 640，再检查建设。T78 依次为决赛、记者、剧本、塔克、角色，技能 Pt 为 3410 → 3514 → 3519 → 4059 → 4124 → 4144。记者和角色的 25 点只在提供相应记录时发放。
- **自选赛。** 日服 T20 比赛 633 先由角色事件给速度 +5，再结算力量 +12、技能 Pt +52、体力 −15、记者牵绊 +15。粉丝从 1,447 到 7,441，首笔事件再增至 7,941，发展 Pt 从 589 到 610。原卡组的 30322 不在本仓卡表，回归借用另一组六卡验证实录入账和建设状态，无法验证原卡组的赛后加成。
- **候选与资格。** [78 张主页](../tests/fixtures/race_panels.json)保留每回合粉丝数和 T14–72 的天气候选。581 个行动候选中有 63 个比赛入口，其中 50 个自选日的 479 条天气候选只用于构造测试清单。按赛历和当日粉丝筛选后保留 334 项，每天 2 至 12 项。回放先检查缺清单时报错，再每天提交一张测试清单验证动作准入。没有逐场实机报名。T13 的三场未胜利赛用合成分支检查，出道已胜时拒绝，未胜且确认可报时开放。

## 怎样录入

在仓根执行 `cargo run --offline --locked --release --bin island -- manual`。这条命令读取当前育成马和卡组。下面的开场示例适用于默认局面。其余实录的赛事编号和人员槽位须与实际角色、卡组及日期对应。

1. `Begin` 先提交当前阶段记录。T1 的输入可以是 `{"phase":"begin","fixed":{"kind":"debut"},"events":[]}`。没有固定事件、也确认没有普通剧情时填写 `{"phase":"begin","events":[]}`。T25、49 提供 `new_year` 的选项和奖励，T31、55 提供 `inheritance` 的实际增量，不能用全零占位。塔克解锁观测可在 JSON 前单独输入 `unlock=hit` 或 `unlock=miss`。
2. `Plan` 使用原来的有序菜单。`Train` 选择动作前可录入 `fans=1151`、`failure=0,0` 或 `filter=5`。前两项分别指定当前粉丝总数和速度格实测失败率 0%。最后一项指定自选赛的最低适性为 C，1–8 对应 G–S。默认不开启额外门槛，固定目标和 URA 不受此筛选影响。卡槽、训练格下标均从 0 开始。
3. 分支日明确选择实际节目编号。如果该日确实没有目标，可按提示输入 `none`。同一目标的多场候选不能全部跳过。自选报名按实际节目和赛前粉丝录入。可先输入 `entries=633` 限制候选，`entries=none` 代表没有可报赛事。主表中的日历、天气以及主页 401 启用位不能单独证明报名资格。未胜利赛还需要出道未胜记录与当日明确清单。
4. `End` 没有任何待发结果时填 `{"phase":"end","events":[]}`。休息、普通外出、重伤或比赛必须另填 `outcome`。非比赛日可在 JSON 前先输入 `fans=总数`。特殊限期按已知结果先输入 `goal=met` 或 `goal=failed`。塔克重复事件可先指定 `repeat=miss`、`repeat=steady`、`repeat=raised` 或 `repeat=capped`，分别表示未触发、触发未升、触发升档、触发但封顶不可判断。
5. 有选项的剧情在 `choice` 内填写 `selected` 和 `total`，均从 1 起算。带次数或互斥约束时提供 `max_times` 或 `exclusive_group`。连续支援事件按本卡槽、系列首段剧情号和段数检查。表外事件仍校验来源、槽位、输入结构和已提供的约束。无法从空数组反推出被漏录的随机剧情。

下面是台服 102902、实录六卡的 T12 赛后输入。首笔奖励已含赛后加成，不能再次乘倍率。该例中第七个人头是理事长，使用零基下标 6。

```json
{"phase":"end","outcome":{"kind":"race","result":{"program_id":1090,"rank":1,"fans":1151,"effects":{"stats":[0,0,3,3,3,39],"limits":[0,0,0,0,0],"vital":0,"max_vital":0,"motivation":0,"bonds":[[6,4]],"hints":[]},"development":60,"goal":"met"}},"events":[]}
```

- `stats` 为速、耐、力、根、智、技能 Pt。五维正奖励填折半前增量，负值和 `limits` 都按引擎原值。每笔奖励独立处理 1200 分界。干劲和牵绊填写净变化，灵感用技能组、稀有度、等级增量。状态改变时提交完整的 `flags` 快照，省略表示不变。必填数值即使为零也要写出。
- 目标赛和 URA 的 `goal` 为 `met` 或 `failed`，自选赛用 `not_required`。最终名次、达标和胜利分开记录。限期按真实等级、名次、次数或粉丝数判断。目标不能报名时，只有已知资格不足或主页明确拒绝，才能登记未报名失败。未结算的中间名次不能代替最终成绩。
- Rust 宿主用 [`settle_events`](../crates/island-core/src/game/mod.rs) 接入当前阶段。成功后调用一次 `Game::next`。输入矛盾或中途发奖失败时，局面及规则流保持原样，可修正后重试。手动终端允许原地更正，管道遇到非法输入会停下。`record_turn` 仅用于建设资源回放，不能作为已经完成前序比赛的证据。URA 校验上一轮晋级与本轮赛事编号，三轮的路线关联尚未核实。

## 复查范围

```powershell
$env:CARGO_NET_OFFLINE = 'true'
$env:CARGO_BUILD_JOBS = '1'
$env:RUST_TEST_THREADS = '1'
cargo fmt --all --check
cargo check --workspace --all-targets --offline --locked
cargo clippy --workspace --all-targets --offline --locked -- -D warnings
cargo test --release --offline --locked -p island-core --lib -- --include-ignored game::racing:: game::schedule:: game::events:: game::replay:: game::training:: game::commands:: game::construction:: game::roster:: config:: data::
cargo test --release --offline --locked -p island-cli --bin island manual::
$env:RUSTDOCFLAGS = '-D rustdoc::broken_intra_doc_links'
cargo doc --workspace --no-deps --offline --locked
./target/check-tools/bin/deslop-please.exe --lang rust
```

`--include-ignored` 包含本地已准备的 [umasim 外部算例](umasim-comparison.md)。干净检出没有 `target/references/umasim-training.json` 时移除此开关并单列未执行的外部算例。赛历和目标表的复查用 [日历导出器](../scripts/export_race_calendar.py)和[目标导出器](../scripts/export_race_goals.py)，分别传入 `--jp <日服主表> --tw <台服主表> --check`。两个脚本按字段或真实字节比较，检查模式不写盘。

## 使用边界

模拟器能接收当前实录、结算并拒绝冲突输入。通用剧情分布、连锁分支概率和比赛胜率尚无可供自主推演的模型。自动训练、随机训练、搜索示例和二期配对入口没有这些输入，会在缺少记录的阶段停止。已确认的塔克参数、人员落位、训练成败和灵感模型仍按原范围工作。完整的未知未来不能靠重放同一局实录生成。S7 和云端 GA 均未启动。
