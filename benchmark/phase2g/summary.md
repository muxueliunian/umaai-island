# 2G-2 九维权重搜索与封存盲测

**冠军 [gen30_c3](winner.toml) 通过全部 5 项门禁。** 相对 `ec60fad` 的旧权重，盲测基策、N=32、N=128 的四档等权官方分增益分别为 **+1232.22、+1024.51、+537.64**。12/12 个分档均差为正，其中 9 个双侧 95% 区间下界为正。

## 从训练到加赛

Colab v6e-1 使用 44 核 CPU，44 个并发进程，每进程局间与 Rayon 各 1 线程。日服 [四档卡组](../decks.json)，搜索关闭 D-ARC。2G-1（`c83c67b`）显式设置熟练路线权重 0.4 和海之家升级倍率 1.0，保留 `ec60fad` 的效果。

九维 CMA-ES 从旧权重出发，初始步长 0.2，每代 10 个候选加同代参照，每档连续 8 个种子。基策快检后按 N=32 相对同代参照的净适应度增益排序。前 30 代使用 10001–10240，298/300 个候选完成搜索，步长降至 0.07123。续至 50 代用到 10400，累计 498/500 个完成搜索，步长降至 0.03934。

两轮各取截至当时的前三名，在同一 Dev 段 `51..=100` 对照 [2E-1 归档](../phase2e1/candidate/)，各 3/3 通过。下表按训练排名列出四档均差，c3 表示第三名。两轮 c3 分别产生于第 13、49 代，均为当轮 Dev 的 N=128 最高分。

| 复核记录 | 策略 | c1 | c2 | c3 |
|---|---|---:|---:|---:|
| [30 代](recheck_gen30.md) · [JSON](recheck_gen30.json) | 基策 | +1327.56 | +2113.91 | +1431.81 |
| 30 代 | N=128 | +649.20 | +593.51 | +651.42 |
| [50 代](recheck_gen50.md) · [JSON](recheck_gen50.json) | 基策 | +1908.84 | +1780.38 | +1828.53 |
| 50 代 | N=128 | +592.88 | +568.95 | +649.71 |

[加赛](playoff_151_200.md)使用 `151..=200`。两名候选均通过门禁，直接配对时两档搜索的区间均跨零。[加赛 JSON](playoff_151_200.json) 的 `winner` 指定 gen30_c3，未记录具体决胜规则。只有该候选进入封存盲测。

| 策略 | gen50_c3 − 旧版 | gen30_c3 − 旧版 | gen50_c3 − gen30_c3 | 直接配对 95% 区间 |
|---|---:|---:|---:|---:|
| 基策 | +1802.51 | +1273.06 | +529.45 | [+416.83, +642.06] |
| N=32 | +1036.26 | +979.69 | +56.57 | [−167.53, +280.67] |
| N=128 | +362.16 | +434.98 | −72.82 | [−205.19, +59.55] |

## 封存盲测 `101..=150`

[逐局与统计](confirm_101_150.json) · [云端原表](confirm_101_150.md)。按同档同种子计算冠军减旧版的官方分差，四档汇总先在同一种子内等权平均。每行 50 对，SE 为差值的样本标准差除以 √50，双侧 95% t 区间取 49 个自由度，未做多重比较校正。均差、SE 和区间沿用云端原表的两位小数。

| 策略 | 档位 | 旧版均分 | 冠军均分 | 均差 | SE | 95% 区间 |
|---|---|---:|---:|---:|---:|---:|
| 基策 | **四档** | 45865.255 | 47097.480 | **+1232.22** | 112.81 | [+1005.53, +1458.92] |
| 基策 | default_tucker | 49385.62 | 52234.20 | +2848.58 | 247.95 | [+2350.31, +3346.85] |
| 基策 | no_tucker | 44391.58 | 44454.52 | +62.94 | 109.01 | [−156.13, +282.01] |
| 基策 | low_lb | 39187.36 | 39289.98 | +102.62 | 127.95 | [−154.51, +359.75] |
| 基策 | tight_race | 50496.46 | 52411.22 | +1914.76 | 213.52 | [+1485.69, +2343.83] |
| N=32 | **四档** | 51486.390 | 52510.900 | **+1024.51** | 103.16 | [+817.20, +1231.82] |
| N=32 | default_tucker | 56638.12 | 57888.66 | +1250.54 | 258.00 | [+732.08, +1769.00] |
| N=32 | no_tucker | 49269.24 | 50574.98 | +1305.74 | 192.77 | [+918.36, +1693.12] |
| N=32 | low_lb | 43654.42 | 44128.80 | +474.38 | 205.97 | [+60.48, +888.28] |
| N=32 | tight_race | 56383.78 | 57451.16 | +1067.38 | 192.89 | [+679.74, +1455.02] |
| N=128 | **四档** | 52983.570 | 53521.215 | **+537.64** | 91.86 | [+353.04, +722.25] |
| N=128 | default_tucker | 58575.78 | 59384.30 | +808.52 | 217.03 | [+372.37, +1244.67] |
| N=128 | no_tucker | 50924.62 | 51391.14 | +466.52 | 137.36 | [+190.48, +742.56] |
| N=128 | low_lb | 44744.96 | 44894.38 | +149.42 | 156.23 | [−164.53, +463.37] |
| N=128 | tight_race | 57688.92 | 58415.04 | +726.12 | 109.34 | [+506.40, +945.84] |

**门禁通过 5/5 项**，分别为 N=128 均差 ≥ +300、基策均差 > 0、两者汇总区间下界均 > 0、两者各档区间上界均 ≥ 0、冠军在两种策略下均无生涯失败。N=32 为补测。三个策略每档两版失败率均为 0%（各 0/50，每版合计 0/600）。基策的 no_tucker、low_lb 和 N=128 的 low_lb 区间跨零。

## 冠军跨集泛化差

Dev 和加赛均参与选拔。前三列为相对旧版的增益，沿用云端原表。后三列用 JSON 未舍入的均差相减，保留三位小数。

| 策略 | Dev | 加赛 | 盲测 | 加赛 − Dev | 盲测 − Dev | 盲测 − 加赛 |
|---|---:|---:|---:|---:|---:|---:|
| 基策 | +1431.81 | +1273.06 | +1232.22 | −158.745 | −199.580 | −40.835 |
| N=32 | 未测 | +979.69 | +1024.51 | — | — | +44.820 |
| N=128 | +651.42 | +434.98 | +537.64 | −216.440 | −113.775 | +102.665 |

**101–150 和 151–200 均已使用。** 复跑只能复核历史结果。下一轮盲测须另行封存未参与训练和选拔的种子段，例如 `201..=250`。

## 历史复现

在 `c83c67b` 仓根用普通 Release 的 `island-tools` 与 NumPy 复跑训练及 Dev。首轮复核后先保留结果，续跑仍用同一目录。

```powershell
cargo build --release --offline --locked -p island-tools --bin island-tools
$run = 'logs/phase2g/replay'
python -B scripts/ga_search.py search --out $run --gens 30 --runs 8 --popsize 10 --sigma0 0.2 --search-n 32 --seed-start 10001 --workers 44
python -B scripts/ga_search.py recheck --out $run --top-k 3 --workers 44
Copy-Item "$run/recheck.json" "$run/recheck_gen30.json"
Copy-Item "$run/recheck.md" "$run/recheck_gen30.md"
python -B scripts/ga_search.py search --out $run --resume --gens 50 --workers 44
python -B scripts/ga_search.py recheck --out $run --top-k 3 --workers 44
```

2G-1 的 `confirm` 要求 Dev 仅一人通过，只测基策与 N=128，无法直接重放本次加赛和三组终评。合入后[默认层](../../data/island_config.toml)已是冠军。以下在合入版仓根用 `bench` 复核历史分数。旧版用 `c83c67b` 的完整配置覆盖，直接用 `ec60fad` 的 TOML 会漏掉拆出的两个权重。

```powershell
cargo build --release --offline --locked -p island-tools --bin island-tools
$tool = './target/release/island-tools.exe'
$env:RAYON_NUM_THREADS = '1'
$dir = 'logs/phase2g/paired'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
git show c83c67b:data/island_config.toml > "$dir/base.toml"
if ($LASTEXITCODE) { throw '无法提取旧版配置' }
Copy-Item benchmark/phase2g/winner.toml "$dir/gen30_c3.toml"
python -B -c "import json; from scripts.ga_search import overlay; print(overlay(json.load(open('benchmark/phase2g/recheck_gen50.json', encoding='utf-8'))['candidates'][2]['genes']))" > "$dir/gen50_c3.toml"
if ($LASTEXITCODE) { throw '无法提取加赛权重' }
foreach ($seed in 151,101) {
    $arms = @('base','gen30_c3')
    if ($seed -eq 151) { $arms += 'gen50_c3' }
    foreach ($n in 0,32,128) {
        $mode = @('--trainer','island')
        if ($n) { $mode = @('--trainer','search','--search-n',$n,'--no-darc') }
        foreach ($arm in $arms) {
            & $tool bench --profile all --seed $seed --runs 50 --threads 1 @mode --island-config "$dir/$arm.toml" --out "$dir/$seed-$n-$arm.json"
            if ($LASTEXITCODE) { throw '评测失败' }
            if ($arm -ne 'base') {
                & $tool compare "$dir/$seed-$n-base.json" "$dir/$seed-$n-$arm.json"
                if ($LASTEXITCODE) { throw '旧版配对失败' }
            }
        }
        if ($seed -eq 151) {
            & $tool compare "$dir/$seed-$n-gen30_c3.json" "$dir/$seed-$n-gen50_c3.json"
            if ($LASTEXITCODE) { throw '加赛直接配对失败' }
        }
    }
}
```

`compare` 逐档配对。复核四档汇总时，对照 JSON 中 `base` 和候选 `raw` 下的逐档 `scores`、`failed`，从首个种子起按升序读取，按上文方法计算 50 对。
