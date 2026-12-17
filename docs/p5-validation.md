# P5 连续实录验收

2026-12-18 · **台服 102902 单局连续验算**。从登场前开始，只在 T1 初始化一次育成状态。按实录选择动作，核对到 T78 最后一笔育成马结局发完、购买技能之前。本局包含塔克，没有训练失败、分身、中途学技能或自选赛。自动模拟未知未来的方案另见[待确认项](next-research.md)。

## 复现

在仓根执行。只需仓内[脱敏轨迹](../tests/fixtures/continuous/dec17.json)和已有的离线依赖。无需原始包、账号或在线插件。

```powershell
cargo run --offline --locked --release --bin island -- replay tests/fixtures/continuous/dec17.json --through 12
cargo run --offline --locked --release --bin island -- replay tests/fixtures/continuous/dec17.json
```

`--through 1–78` 包含当天全部阶段。T12 会完成出道、评价并提交二期计划。默认核对 78 回合。成功在标准输出给一行 JSON，失败返回非零退出码并在标准错误中报告首差。截到指定回合时仍检查文件的 JSON 语法与总长度，只解析该前缀的逐回合内容。

| 核对点 | 实录与计算结果 |
|---|---|
| T1 登场前 | 五维 158/186/135/130/99，技能 Pt 0，体力 100/100，干劲 3，粉丝 1。登场后技能 Pt 120 |
| T6、10 | 发展 Pt 从 156 到 240、399 到 492。海之家先建，速度和耐力设施后建 |
| T12 评价前后 | 比赛后发展 Pt 624，粉丝 1,151，技能 Pt 269。评价后五维 225/266/240/198/133，技能 Pt 329，体力 50→70，灵感合计 6 级，发展 Pt 清零 |
| T15、41、44、56 | T15 先用券再发券。T40 延期建设在 T41 行动前结算。T44 赛后先发角色奖励再加发展 Pt。T56 分开处理建设、训练灵感和塔克 |
| T31、55、65、73 | 两次继承分别更新五维、上限、适性和灵感。T65 面板有 3 券，T73 起由规则清券，原始合宿及 URA 面板未给库存 |
| T78 购买技能前 | 五维 1520/1383/1286/1260/965，技能 Pt 4,144，粉丝 257,872，体力 34/112，干劲 5，固有 Lv4，43 项灵感共 94 级 |

五次评价前发展 Pt 依次为 624、1,022、1,189、1,053、1,188。完整局的 78 次行动包括 36 次普通训练、10 次岛合宿及 URA 训练、12 次耗券岛训练、5 次塔克外出、2 次休息和 13 场目标赛或 URA。T78 的五笔技能 Pt 见[分项验收](simulator-validation.md)。末次购买技能后只剩 24 点，该响应不进入验收。

另查本机同局插件终局文件，技能 Pt 已用 0，剩余 4,144，灵感总等级 94。五维原值为 1840/1566/1372/1320/965，上限为 2566/2244/2240/2000/1428，与上述显示值的换算相符。终局文件与实录来自同一局，不增加统计样本量。

## 哪些数据参与计算

1. [开局与对照](../crates/island-core/src/game/replay/continuous/state.rs)只从 `initial` 初始化五维、上限、体力、干劲、牵绊、粉丝、固有和适性。本局按台服使用六卡，突破档包含一张零突速度卡。开局已有的继承效果由实录提供，不额外生成。
2. [阶段驱动](../crates/island-core/src/game/replay/continuous.rs)使用既有的计划和行动入口。每回合只安装当前人员、海之家、灵感标记与主页启用指令，实际选择须合法。T3 在行动前规划，T12、24、36、48 在评价后规划。58 次训练只提供成败和实际抽中的卡槽与组号。核心独立计算收益、牵绊、等级、建设及发券。动作后的直接响应先于待处理事件核对。
3. [通用剧情](../crates/island-core/src/game/events/known.rs)、继承、休息和[比赛](../crates/island-core/src/game/events/race.rs)使用明确输入的实结。塔克首次同训由规则触发，13 次解锁判定和 23 次重复机会使用观测，无资格时不能多填。重复事件为 13 次封顶、10 次未触发。塔克解锁、第三段外出及外出追加选择按实际请求还原。
4. [灵感选择](../crates/island-core/src/game/events/hints.rs)只读卡槽和卡内组号，从卡池计算属性或技能、封顶及牵绊。共 42 笔，含 10 次建设、5 次评价和 27 次训练。25 次 `801000003` 直接给出领取者，2 次 `400011106` 及建设、评价的 15 次需在本局卡池内按净增量反查。T60 先扣除固定金色提示。T29、71 的两张速卡拥有相同属性组，实际卡槽以协议为准。
5. [状态对照](../crates/island-core/src/game/replay/continuous/state.rs)核对 78 张行动前面板、58 份训练直接响应、78 个回合末状态、5 份评价后状态。对照值不可用于覆盖运行中的局面。回放只检查本局的已选动作，候选全集和其他预览继续由[指令回归](../crates/island-core/src/game/replay/commands.rs)及[训练回归](../crates/island-core/src/game/replay/training.rs)核对。

**边界。** 本局能检验连续结算、状态持久性和已知结果的时点。普通剧情按相邻响应的净变化录入，高于 1200 的正增量用可复现相同显示值的等价原值。不能从显示值唯一反推所有折半前奖励。反查的卡槽也没有提供抽取概率。不得将这份轨迹送入未知未来的搜索分支。

## 重新核对原始证据

[本局专用导出器](../scripts/export_dec17_replay.py)使用 Python 与 msgpack。按时间范围和端点挑选记录，读取 `check_event` 请求中的回合、事件和实际选项。响应的 `select_index` 不能代替 `choice_number`。输出只保留游戏字段。导出器还对照 [P2 机会表](../tests/fixtures/tucker.json)和 [P4 赛奖](../tests/fixtures/race_results.json)，不能把复用的输入再计为新样本。

```powershell
python -I -B -X utf8 scripts/export_dec17_replay.py --packets ../test_env/.portable/packets --check
```

该命令逐字段比较，不改轨迹。去掉 `--check` 将重新生成本局夹具。原始记录驻留本机。12 月 17 日 201 次事件处理全部配对，含 29 次多选。独立检查时按行动请求的回合归属训练响应，其中 8 份响应已显示下一回合，仍须先核对本次训练。

## 专项测试

```powershell
$env:CARGO_BUILD_JOBS = "1"
$env:RUST_TEST_THREADS = "1"
cargo test --offline --locked --release -p island-core --lib -- game::replay::continuous::
cargo test --offline --locked --release -p island-cli --test recording
```

[核心测试](../crates/island-core/src/game/replay/continuous/tests.rs) 11 项、[命令行测试](../crates/island-cli/tests/recording.rs) 2 项全部通过。覆盖 T12、完整终局、改变随机种子、缺项、重复和首差。另在 T6 同时检验漏记、提交前多报一笔灵感、修正重试、已完成阶段的幂等调用，以及换日后可继续结算。
