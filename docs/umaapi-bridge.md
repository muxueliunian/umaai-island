# 台服无人岛 island-bridge v1 接入与验收

适用于台服 2.18.6、剧本 11、`single_mode_pioneer`。进程边界见 [ADR-0005](adr/已采纳/0005-已采纳-台服在线决策采用独立常驻进程.md)。宿主保管局内历史、读档、重发与实际执行。桥接进程只返回建议，连续请求和跨局请求之间不共享可变局面。

## 构建和启动

在 `umaai-island` 根目录使用 PowerShell 7。

```powershell
cargo build --release --locked --offline -p island-cli --bin island-bridge
./target/release/island-bridge.exe
```

**直接无参启动**。无需子命令或工作目录设置。向 `umaapi` 驱动传递下列参数即可指定桥和数据目录。示例假设两个仓库都位于 `C:/src` 下，请按实际位置替换。保留宿主已有的路由、登录及其他选项。

```text
--island-bridge C:/src/umaai-island/target/release/island-bridge.exe
--island-data-root C:/src/umaai-island/data
--island-threads 16
--island-seed 20261220
--island-search-n 32
--island-plan-coarse-n 16
--island-plan-coarse-keep 24
```

输入输出各一条 UTF-8 JSON 对象占一行。每行响应立即刷新。进程串行处理请求，单次搜索在专属 Rayon 线程池里并行。标准错误用于诊断。读到 EOF 正常退出，收到 `shutdown` 返回成功后退出。

首行示例

```json
{"id":"1","cmd":"init","protocol_version":1,"region":"tw","scenario_id":11,"threads":16,"data_root":"C:/src/umaai-island/data"}
```

`init` 成功一次后拒绝再次初始化。变更数据根或线程数要重启。传入路径须为绝对路径，进程再规范化。省略时依次查找程序旁的 `data` 和程序目录上两级的 `data`。默认使用数据根里的两份 TOML。显式线程数须为正数。

握手返回 `protocol_version`、`engine_version`、`region`、`scenario_id`、`data_digest` 和 `capabilities`。能力位为 `taiwan_training`、`actual_card_levels`、`no_tucker`、`panel_verify` 和 `plan_stage`。协议要求的 `data_digest` 是 [初始化代码](../crates/island-cli/src/bridge/init.rs) 中实际加载的文件和编译期内嵌表的 SHA-256。更新卡片效果、塔克事件、灵感、赛历或路线内嵌表后需重编程序。

### 无需游戏客户端的进程冒烟

仓根运行以下命令，预期收到四条成功响应。两个 JSON 夹具为方便阅读采用了多行缩进，发送前要压成单行。

```powershell
$root = (Resolve-Path ./data).Path
$init = @{id='1'; cmd='init'; protocol_version=1; region='tw'; scenario_id=11; threads=16; data_root=$root}
$train = Get-Content -Raw crates/island-cli/tests/bridge_t1.json | ConvertFrom-Json
$plan = Get-Content -Raw crates/island-cli/tests/bridge_plan_t24.json | ConvertFrom-Json
$train.search.search_n = 32
@($init, $train, $plan, @{id='end'; cmd='shutdown'}) |
    ForEach-Object { ConvertTo-Json -InputObject $_ -Depth 30 -Compress } |
    ./target/release/island-bridge.exe
```

## 线格式与缺失值

完整请求见 [T1 行动](../crates/island-cli/tests/bridge_t1.json) 和 [T24 规划](../crates/island-cli/tests/bridge_plan_t24.json)。Rust 输入定义见 [OnlineFrame](../crates/island-core/src/game/restore/online.rs)、[StateInput 和 TuckerInput](../crates/island-core/src/game/restore/state.rs)、[建设输入](../crates/island-core/src/game/construction/restore.rs)、[赛事输入](../crates/island-core/src/game/racing/online.rs)、[搜索参数与动作](../crates/island-cli/src/bridge/decide.rs)。

- `id` 为非空字符串。每个决策请求均带 `correlation`，其中 `chara_epoch` 和 `decision_seq` 是正整数，`turn` 为 1–78 且等于 `state.turn`，`stage` 为 `train` 或 `plan`。响应原样回显。过期判断和防重复提交归宿主。
- `cards` 是卡号乘十加突破档。`card_levels` 为六个实际等级，按槽位对应。先切台服，再装载等级。五维与上限按速、耐、力、根、智传 `displayed` 值，展开下界为 `d + max(0, d - 1200)`。大于 1200 时原值奇偶不可逆。
- `skill_pt` 是当前可用余额。`skill_pt_spent` 单独保留，不重复加回余额。`skill_score` 是已学技能分。已花点却传零分会告警，终局分将缺少这部分。已学三类技能计数与 `skill_tips` 分开，后者按组号、稀有度恢复等级。全部 `chara_effects` 原始 ID 保留，未单独模拟的状态逐项告警。
- `race_aptitudes` 沿用 G=1 至 S=8。场地为草、泥，距离为短、英、中、长，脚质为逃、先、差、追。脚质保留在实录状态，当前自选赛按场地和距离过滤。缺省最低适性取配置 B=6。
- `training_levels` 为含评价和训练模式影响的有效等级。`ordinary_levels` 为普通指令等级。`train_click_counts` 仅累计非合宿普通五训成功次数，保留除以四的余数。普通成功数未知时按等级下界取余数零并告警。T37–40、61–64 两种常态信息都未知则拒绝。
- `seats` 固定六格，最后一格为海之家。卡槽零基，额外 PJ 排除 102、103 及无塔克时的场景 NPC 113。工作人员位置另传 `noncard_positions`。名册 `pj_total` 含缺席者，不能直接用六格人数之和。T3 前为零，T3 起有塔克 6 人、无塔克 5 人，第 2、4 期大好评各追加 3 人。
- 编入有已解锁 106 型固有的支援卡时，`friend_counts` 未知拒绝。团体卡缺 `group_buff_active` 拒绝。单张团体卡只使用当前回合情热标记并告警，多团体卡不能由单一标记表达。蓝星未知按全零，`extra_count` 缺省取 `ai_config.toml`，分别告警。

### 规划、库存与塔克

| 稳定决策点 | 所需事实 |
|---|---|
| T3 规划 | 当日已落位的六格、灵感、工作人员、PJ 名册和主页指令。提交后同日行动 |
| T12、24、36、48 规划 | 已结算前期行动和评价。新一期发展 Pt 为零，锁定计划为空。六个空格、六个 false、两名工作人员位置 null、指令与可报清单为空、目标 null。保留已完成的当日比赛和塔克次日效果 |
| T3–60 行动 | 完整锁定计划含已建项、期初状态和连续优先级。按原顺序重新定价，复核已结算线和当前设施。T37–40 延期，T41 使用建设完成后的稳定帧 |
| T61 起 | 期次 null、预算和发展 Pt 零、计划空、门槛 [0,0]、已结算线零。T65 输入已含赠券的库存，T73 起零券 |

`settled` 是已实际结算的最高 Pt 线，可省或 null，提供时与推导结果交叉校验。T4–72 缺 `tickets` 拒绝，夏合宿不得用页面占位零替代实际库存。T1–3、T73 起可确定为零。六设施直接边须完整提供。规划候选保留现有 `required_slot` 规则。返回 `targets` 按 `priority=1..k` 排列，逐项复核直接边、唯一性、总价及余款。

无塔克传 null。R 10128 或 SSR 30257 传零基 `card_slot`，阶段 0 未遇、1 已遇、2 解锁、3 离场，外出 0–5 段。已发生事件登记剧情号和选择，不重放奖励。多选分支从 1 开始，无选择传 null。`active`、`next` 各为 `{"shared":[0,0,0,0,0,0],"event":0}` 这种结构。前者表示当日，后者表示次日。每个结构都分开提供同训固有的逐槽百分数和全体普通卡的事件百分数。合宿和目标赛当日清零。行动前和 T3 规划的次日效果为零。带塔克时任一效果未知则拒绝，单独的历史不完整但阶段、效果等均已知时告警。

### 双检、赛事与预算

`decide_train` 强制 `verify_panels=true`。取最终可执行五训及 3101 集合，逐项对照同一搜索根的 `training_preview` 和使用相同前置事实的 `panel_preview`。比对两层展示增量之和、技能 Pt、未截断体力变化、失败百分数及发展 Pt。实测值无法进入 `OnlineFrame` 或搜索。目标赛日假亮的 3101 由赛程准入排除，传空面板。

比赛返回 `kind=race`、`command_id=401`、`race_kind=optional|target|final` 和实际 `program_id`。目标赛按路线、目标行与主表核对。URA 10001–10003 是比赛组号，提供唯一可报的实际节目。自选赛先和当日可报清单取交集，再沿用引擎选赛规则。历史按最终赛果单调去重，`fans_gained` 可省。当前粉丝只取 `state.fans`。历史没有逐场累计粉丝和发展 Pt 时，内部赛果记录对应字段为零，原始观测由 `online_history()` 保留。

单候选优先返回 `forced_single`。多候选时 `search_n=0` 走 `baseline`，1–4096 走 `search`。规划粗筛可指定 `plan_coarse_n=1..4096`、`plan_coarse_keep=1..512`。默认 16 和 24。v1 仍要求 `darc` 为布尔值。桥接进程无跨帧历史，两种取值均关闭风险重排和自博弈复评。行动诊断的下标对应原序候选表，样本数取实际推演次数。未采样时分数为 null。规划的 `raw_candidates` 是去除等价顺序后的候选数。

错误响应为 `ok:false`，不含建议。可继续对同一进程发送后续帧。无法解析整行时 `id` 为空串。

| error.kind | 典型触发条件 |
|---|---|
| `panel_mismatch` | 有面板数值偏差。读取 `details.mismatches[]` 的 command_id、field、expected、actual、source。expected 为服务端值 |
| `incomplete_state` | 缺面板、相关卡的友情层数或情热、需要的券库存或塔克临时效果 |
| `unsupported_deck` | 卡组、衣装、突破或实际等级无法装配 |
| `constraint_conflict` | 设施、进度、指令、当期预算、赛程等事实不相容 |
| `invalid_request` | JSON、握手顺序、关联键、命令或搜索参数无效 |
| `internal_error` | 严格推演、统计或内部执行失败 |

## 超级小溪 T29 回归

协议 v1 仍传原始 `state.chara_effects`。组 6 的 6、10、11 与组 10 的 12、13 分别取一个或不取，按[失败率规则](mechanism.md)相加。同组出现多项返回 `constraint_conflict`。离线 [`trainer_bias`](capture_schema.md) 才传合计值。

台服 `run-20261220-064716.turns.jsonl` 中，T28 事件 11291 在 seq 126 添加状态 12。[T29 请求](../crates/island-cli/tests/bridge_t29.json)根据截至 seq 127 的记录还原，衣装 104501、状态 [12, 26]、体力 58/112。五训含智力均为 2%，3101 为 0%。[子进程测试](../crates/island-cli/tests/bridge.rs)同时校验移除 12 后会拒绝该帧。此帧单独计数。

这局从 T1 至 T29 的 29 次行动、3 次规划和 152 个面板已通过 Release 回放，未计入下方六局。单独复核可运行 `cargo test --offline --locked --release -p island-cli --test bridge creek_t29`。使用夹具的零蓝星缺省值和种子 20261220 时，N32 与 N0 均通过六项面板双检并建议塔克外出（390）。具体建议依赖搜索条件，测试只固定面板结果与决策来源。

台服主表给出状态分组和作用方向。[低体力变体](../crates/island-cli/tests/restore.rs)用 12 种组合核对两条预览和搜索分支，包含 11 的 −5 与 13 的 −2。组合和治疗行为属于构造测试。后续推演保留已观测的专属状态，未预测专属剧情何时切换到另一状态。

## 六局回放

使用本机 `umaapi` 结构化回合日志与台服主表，无需账号和网络。脚本按回包顺序重建每个稳定节点，只读取该时点已知的事实。回放时实际轨迹由原记录推进，桥返回的选择不回写实局。

```powershell
$api = 'C:/src/umaapi'
python -I -B -X utf8 scripts/replay_island_bridge.py --umaapi-root $api --search-n 32 --threads 16 --compare-threads 1
python -I -B -X utf8 scripts/replay_island_bridge.py --umaapi-root $api --search-n 0 --threads 16
cargo test --workspace --release --locked --offline
./target/check-tools/bin/deslop-please.exe --lang rust
```

[回放脚本](../scripts/replay_island_bridge.py)读取首局 enriched 和两批 results 的 5 局。2026-12-20 的 Release 实测覆盖 468 次行动、30 次规划。388 次可训练行动共 1940 个五训与 184 个岛训面板，九项差异均为零。80 次强制赛包含 34 次假亮 3101，其中 T31 有 4 次。规划全部通过独立升级图、顺序、预算和余款校验。仓内 [captures_2c](../crates/island-tools/tests/captures_2c/) 的 11 天、58 项面板已匹配到原局，不重复计数。

N32 共 418 次搜索和 80 次单候选，N0 共 418 次基策和 80 次单候选。两个进程 1 线程和 16 线程的 498 个 N32 响应逐字段相同，仅忽略 elapsed_ms。每个进程跨局重问 7 个节点也一致。CPU 为 i7-12800HX，种子 20261220，墙钟含 IPC，排除进程启动与握手。

| 线程 | N32 节点 | 次数 | 均值 ms | 中位 ms | P95 ms |
|---:|---|---:|---:|---:|---:|
| 16 | 可训练行动 | 388 | 10.56 | 10.98 | 17.40 |
| 16 | 建设规划 | 30 | 69.82 | 74.32 | 103.69 |
| 16 | 强制赛 | 80 | 0.55 | 0.54 | 0.79 |
| 1 | 可训练行动 | 388 | 81.79 | 85.23 | 151.62 |
| 1 | 建设规划 | 30 | 572.95 | 593.88 | 834.12 |
| 1 | 强制赛 | 80 | 0.44 | 0.44 | 0.61 |

## 证据边界

- 本次用 Python 根据脱敏记录构造 v1 帧，实际通过 Rust 子进程逐帧决策。未连接游戏服务器，也未运行宿主的在线提交路径。记录未提供开局蓝星和 special_home_id，均传 null，未使用结局信息补全。
- 六局覆盖未满级、无塔克、延期建设、赠券和 URA。独立读档丢失关键历史、团体卡和 R 塔克不能由六局证明。进程错误恢复与负例见 [桥接测试](../crates/island-cli/tests/bridge.rs)，状态与等级检查见 [还原测试](../crates/island-cli/tests/restore.rs)。
- 训练面板吻合只证明当日预览。未来的比赛名次、粉丝、人员与灵感分布、未知事件历史和部分角色状态仍有近似，详见[近似清单](stubs.md)。未来团体状态不外推，状态 9 保留并告警。Tucker 事件倍率中间等级使用主表锚点插值。外部事件选择、技能购买、续关和里程碑仍由宿主处理。
