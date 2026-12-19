# 无人岛基准

[decks.json](decks.json) 固定四档，按 `profile`、`uma_id` 和六个有序卡号复现。卡号末位是突破档，逐槽取该档满级。自选赛默认要求场地和距离适性均至少 B。继承等共用参数见 [ai_config.toml](../data/ai_config.toml)，剧本策略见 [island_config.toml](../data/island_config.toml)。

| 档位 | 评测条件 |
|---|---|
| `default_tucker` | 100101，默认满破六卡，含塔克 |
| `no_tucker` | 同马，仅将 302574 换为 302604，建设预算档 0 |
| `low_lb` | 同马，默认六卡全部改为 0 突，建设预算档 2 |
| `tight_race` | 109001，默认满破六卡，检查目标赛程与粉丝门槛 |

## 2C 基线

2026-12-19 按新的训练失败、逐级词条、逐场粉丝和自选赛规则重录日服四档。[随机](baselines/random-s1-100.json)与[基策](baselines/island-s1-100.json)每档各 100 局，[搜索](baselines/search-n32-no-darc-s1-20.json)每档 20 局，共 880 局。与 2B（`a774c41`）相比，四档各训练员的生涯失败率均未变化。旧版复跑、逐档分差及训练员配对见[同种子对照](../docs/tests_overview.md#四档同种子对照)。

## 复跑与配对

在仓根使用 Release 版 `island-tools`。下列命令先写入 `logs/`，逐份与归档配对。每份文件含全部四档，文件名依次记训练员、搜索条件（如适用）、种子起止值，两端均计入。搜索内部已有并发，示例只并行非搜索局。

```powershell
cargo build --release --offline --locked -p island-tools
$dir = 'logs/bench'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$tool = './target/release/island-tools.exe'
& $tool bench --profile all --trainer random --seed 1 --runs 100 --threads 4 --out "$dir/random-s1-100.json"
& $tool bench --profile all --trainer island --seed 1 --runs 100 --threads 4 --out "$dir/island-s1-100.json"
& $tool bench --profile all --trainer search --search-n 32 --no-darc --seed 1 --runs 20 --threads 1 --out "$dir/search-n32-no-darc-s1-20.json"
& $tool compare "$dir/random-s1-100.json" "$dir/island-s1-100.json"
& $tool compare --common-seeds "$dir/island-s1-100.json" "$dir/search-n32-no-darc-s1-20.json"
foreach ($file in 'random-s1-100.json','island-s1-100.json','search-n32-no-darc-s1-20.json') {
    & $tool compare "benchmark/baselines/$file" "$dir/$file"
}
```

默认按 `(profile, seed)` 严格配对，两侧键集必须相同。`--common-seeds` 按档位分别取种子交集，任一档交集为空即报错。例如上面的搜索对基策每档只比较种子 1–20，核对输出 `pairs = 20`。两种模式均先校验完整输入，拒绝重复档位、同档重复种子、档位集合不一致、同档衣装或六卡顺序不一致。统计仅取配对原始记录，忽略文件内的汇总。

## 统计与重录

- 每档独立统计，生涯失败局也计入。官方分取 `calc_score()`，技能 Pt 取剩余值。五维按速、耐、力、根、智排列，每局保留原始上限 `five_status_limit`。`cap_hits` 逐维比较终值与 `IslandGame::reachable_status_limits()` 给出的可达上限。原始上限超过 1200 时向下取偶，如速 2737 对应 2736、耐 2245 对应 2244。达到可达上限即计触顶。发展 Pt 达标率为大好评总次数除以 `5 × 局数`，未到达期计未达标。比率范围 0–1。耗时从建局后到本局结束，按每局毫秒计，受并发与机器负载影响。
- p50、p90 在升序官方分的零基位置 `(n−1)p` 线性插值。标准误为样本标准差除以 √n。配对时先逐局算候选减基准，再取差值均值和标准误，`z = delta / se`。单局标准误无定义，标准误无定义或为零时 z 无定义。胜平负看候选官方分，失败率变化沿用候选减基准。
- 卡组、配置、数据表、引擎、规则、策略或计分口径改变时，用相同种子块重跑受影响的档位和训练员。先在 `logs/` 与旧记录逐项比较，记录变更原因和差异，确认后再替换对应整份四档文件。仅耗时变化无需重录。
