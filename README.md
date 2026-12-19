# umaai-island

赛马娘「無人島へようこそ -DESIGN YOUR ISLAND-」的独立 Rust 剧本仓。游戏协议使用 `scenarioId = 11`，本仓标识为 `island`。通用模拟和搜索来自 [umaai-next](https://github.com/umaai-project/umaai-next)。

默认使用日服规则，支持带塔克和无塔克卡组。离线局从 T1 自动生成事件、赛果和建设奖励。通过生涯目标后可跑到 T78，错过目标或未满足限期则提前结束。[98 局前向集成测试](docs/tests_overview.md)覆盖了卡表中的 563 张卡，未穷举组合。比赛按头名模拟，粉丝和部分支援效果采用[近似规则](docs/stubs.md)。目前没有实机准确率结论。

## 本地运行

台服 2.18.6 的交互式育成使用 [island-bridge v1](docs/umaapi-bridge.md)。在仓根执行 `cargo build --release --offline --locked -p island-cli --bin island-bridge`，由宿主无参启动 `target/release/island-bridge.exe`，通过标准输入输出交换 JSON Lines。支持回合行动与建设规划。

在仓根使用 PowerShell 7。首次从已有提交的仓库检出后，先运行 `git submodule update --init --recursive`。Rust 版本和组件由 [rust-toolchain.toml](rust-toolchain.toml) 指定。以下命令使用本机已有的依赖缓存。

```powershell
cargo test --workspace --offline --locked --release
cargo build --release --offline --locked -p island-cli --bin island
./target/release/island.exe island
./target/release/island.exe random
./target/release/island.exe search --seed 7
./target/release/island.exe manual
./target/release/island.exe online --root tests/fixtures/replay
cargo run --release --offline --locked -p island-sim --bin compare-plans -- --seed 42 --runs 5
```

- `island` 使用启发式基策，`random` 随机选择，`search` 全程使用 RACE。三者的 `--seed` 同时初始化规则流和决策流。`search --search-n 32` 指定搜索预算，`--search-n 0` 使用基策，风险重排默认关闭，`--darc` 开启，`--no-darc` 显式关闭。`manual` 在决策点交互，无需逐行录入事件。
- `compare-plans` 用共同随机数比较三份二期建设计划，统计 T24 的建设结果，续跑到 T78 输出终局。
- `online` 在指定根目录（默认当前目录）检测插件目录。有插件目录时实时监听，50 ms 超时后继续等待。否则读取文件流，读尽即退出。通用帧缺少完整建设状态，无法据此提供实战建议。本次未修改插件。

## 开发入口

[架构](ARCHITECTURE.md)说明主循环和搜索如何共用状态。[剧本配置](data/island_config.toml)控制估值权重、搜索预算、风险参数、塔克事件概率、外出选择、临时擅长率和已学技能数。查规则见[机制](docs/mechanism.md)与[术语](GLOSSARY.md)，查验证范围见[验收说明](docs/tests_overview.md)。

[阶段二计划](docs/dev_plan.md)列出建设计划剪枝、基策、估值和搜索接口。历史实录验算保留在[文档索引](docs/README.md)，旧的 `replay`、`frames`、`experiment`、`race-check` 命令已移除。
