# 2D 性能剖面复现

在岛仓根目录用 PowerShell 7 按顺序执行。固定[日服卡组](../benchmark/decks.json)、[搜索参数](../data/island_config.toml)和机器负载。每轮换一个输出目录，保留原始 JSON。结果见[基准归档](../benchmark/README.md)与[验收说明](tests_overview.md)。

整局墙钟用普通 Release 的 `bench`。此时不安装计数分配器，不记录阶段耗时或 RACE 探针数据。普通版也支持单独运行 `profile-stages` 和 `profile-root`。`--features profile-allocs` 会安装全进程计数分配器，所有子命令及工作线程都会承担原子计数开销。只在分配检查时启用该特性。

## 普通 Release 构建与固定根

[固定根](../crates/island-tools/src/profile/mod.rs)沿用 [bench 装配](../crates/island-tools/src/bench.rs)。规则流与决策流分别从同一种子开始，由基策推进到游戏回合 `turn + 1` 和阶段同时匹配的位置，在执行该阶段之前枚举合法候选并记录基策下标。建设窗口不匹配或生涯提前失败会报错。每次根搜索都从原种子重置决策流，无法据此还原整局搜索此前的选择。

```powershell
$dir = "logs/perf-$(Get-Date -Format yyyyMMdd-HHmmss)"
New-Item -ItemType Directory -Path $dir | Out-Null
$tool = './target/release/island-tools.exe'
$env:RAYON_NUM_THREADS = '24'
$fixed = '--profile','default_tucker','--seed','1','--no-darc'
$roots = [ordered]@{'3'='plan'; '24'='plan'; '32'='train'; '65'='train'}
$budgets = 32,64,128,256
cargo build --release --offline --locked -p island-tools
if ($LASTEXITCODE) { throw '构建失败' }
& $tool profile-stages @fixed --turn 1 --stage train --repeat 100 --out "$dir/stages-T1.json"
if ($LASTEXITCODE) { throw '阶段计时失败 T1' }
foreach ($t in $roots.Keys) {
    $stage = $roots[$t]
    & $tool profile-stages @fixed --turn $t --stage $stage --repeat 100 --out "$dir/stages-T$t.json"
    if ($LASTEXITCODE) { throw "阶段计时失败 T$t" }
    foreach ($n in $budgets) {
        & $tool profile-root @fixed --turn $t --stage $stage --search-n $n --repeat 3 --out "$dir/root-T$t-n$n.json"
        if ($LASTEXITCODE) { throw "根搜索失败 T$t N=$n" }
    }
}
```

上例展示四档预算的根搜索，正式早停抽样只用 N128、N256。下表供复跑时核对种子 1 的原动作表。下标从 0 开始，建设候选已折叠等价计划。`policy_selected` 是基策选择，搜索结果另见 `measurement.selected`。

| 游戏回合 | 阶段 | actions_len | policy_selected | 粗筛候选 | 精搜候选 |
|---|---|---:|---:|---:|---:|
| T3 | Plan | 70 | 61 | 48 | 24 |
| T24 | Plan | 185 | 39 | 48 | 24 |
| T32 | Train | 9 | 7 | 0 | 9 |
| T65 | Train | 9 | 7 | 0 | 9 |

[阶段计时](../crates/island-tools/src/profile/stages.rs)使用单线程单调墙钟。T1 Train 同时查看基策整局 `full_game` 和单分支 `rollout`。换根后只需比较后者。整局从开局副本开始，排除初始克隆。分支从 `fork_for_rollout` 开始，种子按位取反，直接执行基策根动作并完成根阶段，后续推进到终局。`elapsed_ns` 累计全部重复，`mean_ns` 为单次均值。

[事件计时](../crates/island-core/src/game/mod.rs)只包围 Begin、End 内的 `run_event`，生成事件仍计入父阶段。Plan、Train 内另列枚举、选择和提交。按 `parent` 区分同名行。仅累加顶层 `inclusive_ns` 或所有行的 `exclusive_ns`，两者都应等于总耗时。`other` 含未单列的循环和计时开销。

两份报告中 `list_actions` 的测量范围不同。`profile-stages` 只计阶段内部 `decision_actions()` 枚举候选的耗时，训练员直接借用切片。`profile-allocs` 统计公开接口 `Game::list_actions()` 的分配，包含 `into_vec()` 返回列表的开销。Train 阶段将切片复制成 `Vec` 产生的分配只计入后者。

[根计时](../crates/island-tools/src/profile/root.rs)逐次记录 `timings`，比较时取三次中位数。[外层](../crates/island-core/src/search/observation.rs)计整个选择过程，排除建根和原动作枚举。[内核](../umaai_next/crates/umasim/src/search/flat_search.rs)的 `kernel_ns` 为粗筛和精搜探针耗时之和。两者均用单调墙钟，各自除以两轮合计成功推演数得到摊销耗时。并行工作有重叠，不能当作 CPU 时间或单分支延迟。单候选直取时无采样，两个每次推演耗时字段均为 `null`。

## 无探针整局计时

对照 [2C 归档](../benchmark/README.md)逐档、逐种子核对基策 400 局和关闭 D-ARC 的 N32 搜索 80 局，逐字段检查非计时结果。固定根也要与基准逐项核对候选、采样次数、统计位模式和中选动作。下方命令仅复跑 2D 搜索，需先独立确认这些结果一致。

只跑无探针组。N32、64、128、256 各跑四个卡组，每个卡组用种子 1–50，共 800 局。按卡组、种子配对，核对衣装和六卡顺序，用 `elapsed_ms` 比较整局墙钟。`--threads 1` 控制局间并发，局内仍用 Rayon 的 24 个工作线程。

```powershell
foreach ($n in $budgets) {
    & $tool bench --profile all --trainer search --seed 1 --runs 50 --threads 1 --search-n $n --no-darc --out "$dir/clean-n$n.json"
    if ($LASTEXITCODE) { throw "整局搜索失败 N=$n" }
}
```

可选的 `--search-stats` 仅用于关闭 D-ARC 时的单独诊断，本次整局计时不启用。

## 固定根早停抽样

正式节省率只取已有的 `default_tucker` 种子 1 固定根报告，分别统计 N128 和 N256。每档取 T3、T24 的 Plan 和 T32、T65 的 Train，按各根 `measurement.totals.budget` 加权，即 `Σ(budget − planned) / Σbudget`。每根只计一次，重复计时不增加样本。该结果仅描述这四个根，不能代表整局或其他卡组的节省率。固定根关闭 D-ARC，未覆盖风险重排和独立复评。

- [建设限宽](../crates/island-core/src/search.rs)仅在 Plan 超过 24 个候选时启动。按估值最多取 48 个，每个粗筛预算 16，按均值留 24 个，恢复原序再精搜。对照 `original_index`、各轮存活集 `sh_rounds`、`mean_bits` 与 `terminal_bits`。重复重放自动检查非计时结果。
- [RACE](../umaai_next/crates/umasim/src/search/flat_search/race.rs)首轮每候选采样 `min(64, N)`。达到预算即结束，尚有预算才按共同随机数配对差淘汰，存活候选累计目标翻倍至预算上限。只剩一个就停。N 为 32 或 64 时不会触发轮间淘汰。
- [统计](../crates/island-core/src/search/observation.rs)按粗筛和精搜分别累计，再合计。同一动作进入两轮计两次。淘汰率为 `eliminated / candidates`，分子仅含 RACE 内未留到最后的候选，不含建设限宽。节省率为 `(budget - planned) / budget`，预算按各次入场候选数乘该次单候选预算后求和，含唯一幸存者未用完的额度。分母为零时无定义。
- `planned = succeeded + failed`。严格推演遇错会中止，合法生涯失败仍有终局评分。节省的样本比例不能直接换算成墙钟降幅。

## 分配计数与红线

另建带计数器的 Release。[Release 集成测试](../crates/island-tools/tests/baselines.rs)固定 `default_tucker`、种子 1 和 Train。T32 的单次推演验收上限为 650 次、36,000 字节。以下上限均含等号。

| 项目 | T32 | T65 |
|---|---:|---:|
| 每个合法训练预览（五训和岛训练逐项检查） | 0 次 | 1 次 |
| 行动面板 `action_board` | 0 次 | 0 次 |
| 基策选择 `select_action` | 0 次 | 0 次 |
| 公开候选列表 `list_actions` | 1 次 | 1 次 |

命令行检查单次推演和公开预览上限，另外三项由集成测试检查。[公开预览](../crates/island-core/src/game/training/mod.rs)包含展示值换算和灵感槽位收集。[估值](../crates/island-core/src/value/mod.rs)直接使用内部成败结果，单次预览的分配不能直接乘以候选数来估算基策开销。保留两份 JSON 供跨版本对照。计数结束后重建普通 Release。

```powershell
cargo build --release --offline --locked -p island-tools --features profile-allocs
if ($LASTEXITCODE) { throw '计数版构建失败' }
try {
    & $tool profile-allocs @fixed --turn 32 --stage train --search-n 32 --max-rollout-allocs 650 --max-rollout-bytes 36000 --max-preview-allocs 0 --out "$dir/alloc-T32.json"
    if ($LASTEXITCODE) { throw 'T32 分配检查失败' }
    & $tool profile-allocs @fixed --turn 65 --stage train --max-preview-allocs 1 --out "$dir/alloc-T65.json"
    if ($LASTEXITCODE) { throw 'T65 分配检查失败' }
} finally {
    cargo build --release --offline --locked -p island-tools
    if ($LASTEXITCODE) { throw '普通 Release 重建失败，停止计时' }
}
```

[分配计数](../crates/island-tools/src/profile/allocs.rs)按进程统计成功申请。次数为 `allocs + reallocs`，重分配计新尺寸全额，字节不扣释放，无法推算峰值或存活量。各操作独立测量，不可相加。红线检查预热后的单次推演及每个合法训练预览，无预览时指定预览上限也会失败。超限先写报告再返回非零。显式给出 `--search-n` 才追加预热后的无探针搜索计数，含全部工作线程，不受单分支红线约束。

[`profile-allocs` 的 `rollout`](../crates/island-tools/src/profile/allocs.rs) 固定基策根动作，将种子按位取反后直接调用 `IslandTerminal::simulate`，与 [`profile-stages` 的独立分支](../crates/island-tools/src/profile/stages.rs)一样跳过 RACE，保留引擎默认诊断。带 `--search-n` 的 `search` 在预热后统计生产搜索中全部入选候选的开销，RACE 在 [`sample_race_first`](../umaai_next/crates/umasim/src/search/flat_search.rs) 和 [`finish`](../umaai_next/crates/umasim/src/search/flat_search/race.rs) 中分别调用 `DiagGuard::suppress` 抑制诊断。将 `search.total` 中的分配次数或字节数除以 `succeeded`，所得均值分摊了不同动作、种子的推演以及搜索本身的开销，不能与固定单分支的计数互换，也不能把差异归因于单一因素。

## 热点与取舍

在 Windows x64、i7-12800HX 上，用 CDB 非侵入式采样原版 `8c7273d` 的四档搜索。119 个有效快照共取得 2,524 条推演线程栈。按栈内出现过该符号的比例看，最常见的路径是基策选动作时逐项预览训练。

| 路径 | 栈命中率 |
|---|---|
| 决策与预览 | `select_action` 58.4%、`calculate` 43.9%、`training_preview` 40.6% |
| 训练计算 | `SupportEffects::resolve` 11.2%、`lower` 8.6%、`Training::effects` 8.1% |
| 事件与候选 | `Board::event` 7.5%、`ensure_action` 5.4%、`list_actions` 4.1%、`positions` 4.1% |
| 分支与建设 | `clone` 0.8%、`greedy` 0.2% |

Windows 堆函数占顶帧的 18.9%。同一条栈可命中多行，内联和最近符号归属也会造成偏差。比例不能相加，不能据此估算耗时或判断锁竞争。中途另以带符号的 Release 核对路径，70 个含推演的快照共 1,544 条栈，选择动作命中 802 条，训练计算命中 543 条，堆函数位于顶帧的有 119 条。两批采样只用于定位，阶段耗时另看[计时报告](../benchmark/README.md)。

- **减少重复准备。** [行动估值](../crates/island-core/src/value/mod.rs)在一次决策内复用[准入和赛程](../crates/island-core/src/game/commands.rs)，直接读取训练成败结果。阶段内借用候选切片，推演中的单份贪心计划也免建列表。[赛事测试](../crates/island-core/src/game/racing/tests.rs)核对自选赛顺序和跨限期粉丝缺口。
- **减少临时分配。** [直接遍历站位](../crates/island-core/src/game/roster.rs)，用位掩码记录参训和友情卡槽，常用[支援效果](../crates/island-core/src/game/training/support.rs)与塔克擅长槽位采用内联存储。复用灵感组候选时保留抽取顺序，[测试覆盖超出内联容量的情况](../crates/island-core/src/game/events/hints/tests.rs)。
- **保持计算边界。** [设施效果](../crates/island-core/src/data/training.rs)按含路线的完整状态索引，普通训练各属性共用倍率。[数值计算与边界测试](../crates/island-core/src/game/training/numeric.rs)区分宽整数乘积和缩位系数，保持逐项友情乘算、六位有效数字截断和最终取整顺序。

克隆和贪心构造命中较少，保留原算法。调整[建设限宽](../crates/island-core/src/search.rs)会改变精搜候选，调整策略或[默认预算](../data/island_config.toml)也会改变对照条件，因此均保持原样。跨版本按固定根和[整局回归](tests_overview.md)核对非计时结果。
