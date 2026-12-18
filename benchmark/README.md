# 无人岛基准

[decks.json](decks.json) 固定四档，按 `profile`、`uma_id` 和六个有序卡号复现。卡号末位是突破档。继承等共用参数见 [ai_config.toml](../data/ai_config.toml)，剧本策略见 [island_config.toml](../data/island_config.toml)。

| 档位 | 评测条件 |
|---|---|
| `default_tucker` | 100101，默认满破六卡，含塔克 |
| `no_tucker` | 同马，仅将 302574 换为 302604，建设预算档 0 |
| `low_lb` | 同马，默认六卡全部改为 0 突，建设预算档 2 |
| `tight_race` | 109001，默认满破六卡，检查目标赛程与粉丝门槛 |

## 复跑与配对

在仓根使用 Release 版 `island-tools`。以下是正式重录命令，会写入 `baselines/`。试跑时将输出改到 `logs/`。每份文件含全部四档，文件名依次记训练员、搜索条件（如适用）、种子起止值，两端均计入。搜索内部已有并发，示例只并行非搜索局。

```powershell
cargo build --release --offline --locked -p island-tools
New-Item -ItemType Directory -Force -Path benchmark/baselines,logs | Out-Null
$tool = './target/release/island-tools.exe'
$dir = 'benchmark/baselines'
& $tool bench --profile all --trainer random --seed 1 --runs 100 --threads 4 --out "$dir/random-s1-100.json"
& $tool bench --profile all --trainer island --seed 1 --runs 100 --threads 4 --out "$dir/island-s1-100.json"
& $tool bench --profile all --trainer search --search-n 32 --no-darc --seed 1 --runs 20 --threads 1 --out "$dir/search-n32-no-darc-s1-20.json"
& $tool compare "$dir/random-s1-100.json" "$dir/island-s1-100.json"
```

搜索对照从基策原始记录中按种子取 1–20，丢弃百局汇总，临时文件不归档。配对键为 `(profile, seed)`，重复、两侧键集不一致或同档衣装与有序卡组不匹配时报错。

```powershell
$base = Get-Content -Raw "$dir/island-s1-100.json" | ConvertFrom-Json
$slice = foreach ($p in $base.profiles) {
    $runs = @($p.runs | Where-Object { $_.seed -ge 1 -and $_.seed -le 20 })
    if ($runs.Count -ne 20) { throw "档位 $($p.profile) 缺少配对记录或含重复记录" }
    @{ profile = $p.profile; uma_id = $p.uma_id; cards = $p.cards; runs = $runs }
}
@{ profiles = @($slice) } | ConvertTo-Json -Depth 12 | Set-Content -Encoding utf8 logs/island-s1-20.json
& $tool compare logs/island-s1-20.json "$dir/search-n32-no-darc-s1-20.json"
```

## 统计与重录

- 每档独立统计，生涯失败局也计入。官方分取 `calc_score()`，技能 Pt 取剩余值。五维按速、耐、力、根、智排列，每局保留原始上限 `five_status_limit`。`cap_hits` 逐维比较终值与 `IslandGame::reachable_status_limits()` 给出的可达上限。原始上限超过 1200 时向下取偶，如速 2737 对应 2736、耐 2245 对应 2244。达到可达上限即计触顶。发展 Pt 达标率为大好评总次数除以 `5 × 局数`，未到达期计未达标。比率范围 0–1。耗时从建局后到本局结束，按每局毫秒计，受并发与机器负载影响。
- p50、p90 在升序官方分的零基位置 `(n−1)p` 线性插值。标准误为样本标准差除以 √n。配对时先逐局算候选减基准，再取差值均值和标准误，`z = delta / se`。单局标准误无定义，标准误无定义或为零时 z 无定义。胜平负看候选官方分，失败率变化沿用候选减基准。
- 卡组、配置、数据表、引擎、规则、策略或计分口径改变时，用相同种子块重跑受影响的档位和训练员。先在 `logs/` 与旧记录逐项比较，记录变更原因和差异，确认后再替换对应整份四档文件。仅耗时变化无需重录。
