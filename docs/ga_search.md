# 十三维 CMA-ES 搜索

[优化器](../scripts/ga_search.py)需要 **Python 3.11+ 和 NumPy**，调用普通 Release 版 `island-tools`。启动时用标准库 `tomllib` 从[剧本配置](../data/island_config.toml)的 `[trainer]` 读取十三项默认权重（原九维中 `vital_weight` 上界放宽至 `6.5`，新增 `vital_curve`、`tucker_weight`、`facility_weight`、`failure_penalty`），按基因顺序校验范围并初始化 CMA-ES。下列命令从仓根运行。

- 2026-12-19（UTC）在 Colab v6e-1 上完成 2G-2 九维搜索与评测，见[2G-2 汇总](../benchmark/phase2g/summary.md)。
- 2026-12-20 至 2026-12-21 在 Colab v5e-1 上完成 Phase 3 多卡组十三维搜索与台/日服封存盲测，合入冠军 `c1`，见[Phase 3 汇总](../benchmark/phase3/summary.md)。

## 本机冒烟与断点

```powershell
cargo build --release --offline --locked -p island-tools --bin island-tools
python scripts/ga_search.py search --smoke --gens 1 --out logs/phase3_ga/smoke
python scripts/ga_search.py search --smoke --resume --gens 2 --out logs/phase3_ga/smoke
```

首次使用新目录。冒烟默认 4 个候选、每档 2 局、N=16。第二条搜索命令把**总代数**续至 2。每代结束原子替换 `gens.jsonl`、`state.npz`、`best.toml`，最后以 `state.json` 确认进度。续跑保留原目录和配置，未完成的代会重跑。`best.toml` 可传给 `bench --island-config`，没有候选通过快检时写入默认权重。

断点保存十三项默认值、取值范围、卡组、服别和两份配置原文。默认值变更后，旧断点无法在新配置下续跑或复核。用新目录重新搜索，保留旧目录供历史对照。

## Colab 执行与回传

```powershell
python scripts/colab_ga.py --dry-run --reuse-session --session island-ga
python scripts/colab_ga.py --poll-tpu v6e1,v5e1 --recheck --top-k 3 --max-minutes 240
```

第一行只打印远端脚本和命令，不访问网络。第二行需要已登录的 `colab` CLI，并发轮询 `v6e1` 与 `v5e1`（隔离 `--config` 状态文件、自动注入 `COLAB_CLI_REQUEST_TIMEOUT=360` 防 TPU 冷启动提前超时、连续 `412 precondition failed` 自动中止防孤儿机、撞车时立刻 `colab stop` 多余实例）。也可改用 `--reuse-session --session <名>` 或单型号 `--tpu v6e1|v5e1` / `--gpu G4|L4|A100|T4`。搜索使用 CPU。

[远端脚本](../scripts/colab_ga.py)在本地 `HEAD` 领先 `origin/main` 或传入 `--bundle` 时自动打包源码与数据覆盖包上传，否则上传相对 `HEAD` 的 LF 补丁。远端检出源码、按需安装固定版 Rust 和 NumPy、离线锁定构建 Release 工具后全程使用会话本地盘。每代打印摘要，结束后下载到 `logs/phase3_ga/<run-id>/`。注意单次 `colab exec` 在 4 小时左右可能触发 WebSocket 断连，但远端内核会继续运行，可通过 `colab download` 拉取 `remote.log` 和产物。

默认按可用 CPU 数并发，Linux 同时检查 `nproc`、亲和性和 cgroup 配额。按候选、卡组与连续种子段拆分进程，单进程固定 `--rayon-threads 1 --bench-threads 1`，用 `--workers` 限制并发。

## 排序与复核

- `search` 默认采用台服 8 档正交矩阵 [ga_decks.json](../benchmark/ga_decks.json)（`--server tw`），30 代、每代 12 个候选、初始步长 `0.12`、每档 8 局、N=32。默认从种子 `20001` 逐代滚动，自动拒绝与历史保留区间（`1–350`、`10001–10400`）及当前 Dev/Blind 区间相交。每代额外跑默认参照，所有候选复用同一组种子。`--max-minutes` 在每代完成后检查，不含后续复核。
- 任一档基策出现生涯失败或落后默认超过 3000 分即跳过搜索。通过者按全档等权搜索均分，扣除 `20000 × 失败率` 和按四档等价尺度缩放的单档大跌惩罚（`4 × mean(max(-400 - delta, 0))`）。搜索关闭 D-ARC。跨代按相对同代参照的净增益去重排序。
- 在云端或本机可单独运行 `python scripts/ga_search.py recheck --out <目录> --top-k 3`，默认在 `--dev-seed 201`（50 种子）复核前三名，门槛默认 `--min-search-gain 150`。
- 每个种子先将全档差值等权平均，再用 50 对计算标准误和双侧 95% t 区间。入围要求：N=128 均差不低于门槛、基策总均差为正、两者汇总区间下界均为正、**N=128 各档区间上界均不为负**、且两种策略均无生涯失败。若多名候选同时通过 Dev 门禁，`confirm` 可显式指定 `--candidate <1基排名>` 与 `--allow-blind`。

### Dev 基线复用

仅当卡组为日服四档 `benchmark/decks.json` 且 Dev 为 `51–100` 时，基策和 N=128 才会检查 [2E-1 归档](../benchmark/phase2e1/candidate/)；默认层已变更或其他卡组/服别均按当前默认值重跑，记为 `bench`。

## 种子使用记录

| 种子 | 已有用途 | 状态 |
|---|---|---|
| 1–50 | 2D / 2E-1 基准与回归 | 公开基准 |
| 51–100 | 2E-1 Val 与 2G-2 Dev | 已使用 |
| 101–150 | [2G-2 封存终评](../benchmark/phase2g/confirm_101_150.md) | 已封存消费 |
| 151–200 | [2G-2 两名候选加赛](../benchmark/phase2g/playoff_151_200.md) | 已使用 |
| 201–250 | [Phase 3 Dev 复核](../benchmark/phase3/recheck_gen30.md) | 已使用 |
| 301–350 | [Phase 3 封存终评](../benchmark/phase3/blind_301_350.md) | 已封存消费 |
| 10001–10400 | 2G-2 50 代训练 | 已使用 |
| 20001–20240 | Phase 3 30 代训练 | 已使用 |

**`1–350`、`10001–10400`、`20001–20240` 均已使用，不能再作新盲样。** 下一轮重大调整请通过 `--dev-seed`、`--blind-seed`、`--seed-start` 指定全新号段（例如 Dev `351–400`、Blind `401–450`、Train `30001+`）。

设计背景见 [ADR-0004](adr/已采纳/0004-已采纳-离线搜索优化与种子隔离.md)。
