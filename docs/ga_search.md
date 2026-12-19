# 九维 CMA-ES 搜索

[优化器](../scripts/ga_search.py)需要 **Python 3.11+ 和 NumPy**，调用普通 Release 版 `island-tools`。启动时用标准库 `tomllib` 从[剧本配置](../data/island_config.toml)的 `[trainer]` 读取九项默认权重，按基因顺序校验范围并初始化 CMA-ES。下列命令从仓根运行。

2026-12-19（UTC）在 Colab v6e-1 的 44 核 CPU 上完成 2G-2 搜索与评测。本机于 2026-12-20 合入 `gen30_c3`。候选筛选、加赛、封存终评和胜出权重见[2G-2 汇总](../benchmark/phase2g/summary.md)。

## 本机冒烟与断点

```powershell
cargo build --release --offline --locked -p island-tools --bin island-tools
python scripts/ga_search.py search --smoke --gens 1 --out logs/phase2g/smoke
python scripts/ga_search.py search --smoke --resume --gens 2 --out logs/phase2g/smoke
```

首次使用新目录。冒烟默认 4 个候选、每档 2 局、N=16。第二条搜索命令把**总代数**续至 2。每代结束原子替换 `gens.jsonl`、`state.npz`、`best.toml`，最后以 `state.json` 确认进度。续跑保留原目录和配置，未完成的代会重跑。`best.toml` 可传给 `bench --island-config`，没有候选通过快检时写入默认权重。

断点保存九项默认值、取值范围、卡组和两份配置原文。默认值变更后，旧断点无法在新配置下续跑或复核。用新目录重新搜索，保留旧目录供历史对照。

## Colab 执行与回传

```powershell
python scripts/colab_ga.py --dry-run --reuse-session --session island-ga
python scripts/colab_ga.py --reuse-session --session island-ga --max-minutes 120 --recheck --top-k 3
```

第一行只打印远端脚本和命令，不访问网络。第二行实际运行，需要已登录的 `colab` CLI。复用时将 `--session` 填为实际会话名，例如 `--session v6e-1`。`--reuse-session` 不会自动创建或停止会话，每次运行都会新建目录。续跑已有断点请用上面的 `search --resume`。

去掉 `--reuse-session` 可新建会话，按需添加 `--high-mem`。机型参数可选 `--tpu v6e1|v5e1` 或 `--gpu G4|L4|A100|T4`，实际命令只填写其中一个型号。搜索使用 CPU。

[远端脚本](../scripts/colab_ga.py)要求远端能读取 GitHub 源仓、当前 HEAD 和子模块。它上传相对 HEAD 的 LF 补丁，仅涵盖两份 Rust 配置源码、默认 TOML 与优化器。远端检出源码并应用补丁，按需安装固定版 Rust 和 NumPy，缺少依赖缓存时执行 `cargo fetch --locked`，随后离线锁定构建 Release 工具。全程使用会话本地盘。每代打印摘要，结束后下载到 `logs/phase2g/<run-id>/`。执行失败也会尝试回传，查看 `remote.log`，下载失败时趁会话仍在按提示重试。

默认按可用 CPU 数并发，Linux 同时检查 `nproc`、亲和性和 cgroup 配额。按候选、卡组与连续种子段拆分进程，单进程固定 `--rayon-threads 1 --bench-threads 1`，用 `--workers` 限制并发。若内存紧张，先降低进程数。

## 排序与复核

- `search` 默认 20 代、每代 10 个候选、初始步长 0.2、每档 4 局、N=32。从种子 10001 逐代滚动，拒绝与 51–150 相交。每代额外跑默认参照，所有候选复用同一组种子。`--max-minutes` 在每代完成后检查，不含后续复核。
- 任一档基策出现生涯失败或落后默认超过 3000 分即跳过搜索。通过者按四档等权搜索均分，扣除 20000 倍失败率和各档落后超过 400 分的部分。搜索关闭 D-ARC。跨代按相对同代参照的净增益去重排序。
- 在云端也可单独运行 `python scripts/ga_search.py recheck --out <目录> --top-k 3`。固定 Dev 51–100，默认复核前三名。基线来源见 `recheck.json` 的 `baselines`，配对表见 `recheck.md`。
- 每个种子先将四档差值等权平均，再用 50 对计算标准误和双侧 95% t 区间。入围要求 N=128 均差至少 +300、基策均差为正、两者区间下界均为正、各档区间上界均不为负且两种策略均无生涯失败。

### Dev 基线复用

基策和 N=128 分别检查 [2E-1 归档](../benchmark/phase2e1/candidate/)。2G-2 合入后，两份归档的默认层都已过期，两项基线均会重跑。

| 归档检查结果 | 处理 |
|---|---|
| 数据有效，内嵌剧本配置原文统一换行后与当前默认层一致 | 复用该项归档，记为 `archive` |
| 缺文件，或数据有效但默认层不同 | 按当前默认值重跑该项，记为 `bench` |
| 格式错误、缺少 `[trainer]`、评测设置、卡组或种子不符 | 报错并停止复核 |

旧默认层须能解析为 TOML，且 `[trainer]` 表非空。九项权重中已出现的字段须为有限数值，允许缺项，不按当前搜索范围校验。已排除归档的继承和赛程设置不用于本轮评测。实时评测若返回不同的默认层，直接报错。

## 种子使用记录

| 种子 | 已有用途 | 当前工具限制 |
|---|---|---|
| 51–100 | Dev 复核 | `recheck` 固定使用此段 |
| 101–150 | [封存终评](../benchmark/phase2g/confirm_101_150.md) | `confirm` 固定使用此段，仅接受唯一通过 Dev 的候选，须显式 `--allow-blind` |
| 151–200 | [两名候选加赛](../benchmark/phase2g/playoff_151_200.md) | 没有加赛子命令，训练参数也不会自动排除此段 |

**101–200 已使用，不能再作新盲样。** 今后重大调整可另行封存 201–250 等未用区间，并从训练和复核中排除。现有 `confirm` 只评基策和 N=128，无法指定新号段或直接复现本次含 N=32 的终评。Colab 封装仅执行训练和可选的 Dev 复核。

设计背景见 [ADR-0004](adr/已采纳/0004-已采纳-离线搜索优化与种子隔离.md)。
