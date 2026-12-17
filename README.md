# umaai-island

赛马娘「無人島へようこそ -DESIGN YOUR ISLAND-」的独立 Rust 剧本仓。游戏协议使用 `scenarioId = 11`，本仓标识为 `island`。通用模拟和搜索来自 [umaai-next](https://github.com/umaai-project/umaai-next)。

**已用台服六卡实录从开局连续核对至 T78。** [P5 连续验算](docs/p5-validation.md)记录开局、每次行动、评价和终局的核对范围。 [P1–P4 分项验收](docs/simulator-validation.md)覆盖支援卡条件、塔克判定、通用剧情和实际赛果。缺少关键输入时会停在相应阶段。在线入口只能读取通用帧，尚不能给出实战建议。

## 开发入口

| 需要了解 | 文档 |
|---|---|
| 一期计划从提交到发券的过程 | [无人岛机制](docs/mechanism.md) |
| 哪些结论已有实录，哪里需要补样本 | [证据与待确认项](docs/intake.md) |
| 模拟、搜索与在线还原的分工 | [架构](ARCHITECTURE.md) · [引擎接入决策](docs/adr/已采纳/0001-已采纳-独立剧本仓与引擎边界.md) |
| 录入事件、比赛与查看验收边界 | [模拟器分项验收](docs/simulator-validation.md) · [机制证据](docs/simulator-audit.md) |
| 验算完整实录、复查下一阶段选型 | [P5 单独验收](docs/p5-validation.md) · [P6、P7 与 S8 调研](docs/next-research.md) |
| 距离实机建议还有哪些工作 | [与午式骏大祭的进度对照](docs/matsuri-comparison.md) |
| 当前任务与验收 | [开发计划](docs/dev_plan.md) · [验收说明](docs/tests_overview.md) · [S6 专项与二期对照](docs/s6-validation.md) |
| 领域词汇 | [术语表](GLOSSARY.md) |

## 本地运行

在仓根使用 PowerShell 7。首次从已有提交的仓库检出后，先运行 `git submodule update --init --recursive`。Rust 版本和组件由 [rust-toolchain.toml](rust-toolchain.toml) 指定。以下命令使用本机已有的依赖缓存。

```powershell
cargo test --offline --locked --release -p island-core game::replay
cargo run --offline --locked --release --bin island -- --help
cargo run --offline --locked --release --bin island -- replay tests/fixtures/continuous/dec17.json
cargo run --offline --locked --release --bin island -- manual
cargo run --offline --locked --release --bin island -- online --root tests/fixtures/replay
```

`island replay` 默认验算到 T78，追加 `--through 12` 可只核对首期和二期计划。`island manual` 在 Begin 和 End 分别读取一行已知结果。T1 只有登场时输入 `{"phase":"begin","fixed":{"kind":"debut"},"events":[]}`。命令、例子和必填字段见[录入说明](docs/simulator-validation.md)。`island online --root <目录>` 仅验证通用帧。自动、随机、搜索和二期配对入口缺少通用事件源，会在 T1 停止。

[剧本配置](data/island_config.toml)控制塔克事件概率、选项、临时擅长率和已学技能数。静态资产、赛历与目标表的加载方式见[架构](ARCHITECTURE.md)。`island-ai` 发布入口目前只支持版本查询。

## 下一步

[后续工作](docs/dev_plan.md)先确定在不读取未来实录的条件下，如何处理未知剧情和赛果。S7、云端 GA 和搜索实验均未启动。保留 RACE + D-ARC 作为候选基线。
