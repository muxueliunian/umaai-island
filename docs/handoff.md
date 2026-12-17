# 无人岛开发交接

截至 2026-12-18，S1 至 S6 完成历史验收，[P1 至 P4](simulator-validation.md)已按已知结果模式分别验收。[P5](p5-validation.md)已连续核对一局。[P6、P7、S8](next-research.md) 的 A–G 已同意，执行中按用户要求暂停。尚无实战 AI。先读 [AGENTS.md](../AGENTS.md) 和 [AGENT.md](../AGENT.md)。S7、回合搜索和 GA 暂缓，云端调参另行安排。

## 暂停点与恢复顺序

2026-12-18 首次本地提交保存当前暂停点。项目保持暂停，等待恢复指示。游戏期间保持 PowerShell 7、Idle、单逻辑核、单任务、离线，不并行跑 Cargo 和架构检查。不要运行 AI、搜索或 GA，不改插件和引擎。

粉丝数只需近似到能判断参赛门槛和支援卡固有条件。后续不再追求逐场倍率和取整精度。实录回放和离线帧核对仍保留原始数值。

1. 先确认最新接收端编译。上一轮 Clippy 在并行编辑中的 [offline.rs](../crates/island-core/src/game/restore/offline.rs) 发现两处端点枚举与字符串比较，架构检查提示字段访问过宽。子代理已改用枚举并收拢字段，最后一版还没重跑。通用帧入口迁至 [restore/mod.rs](../crates/island-core/src/game/restore/mod.rs)。
2. [P6 实验](../crates/island-core/src/game/events/experiment/mod.rs) 先前 10 项核心、2 项终端通过。用户随后指定只接实包能核实的剧情，分析器只列参考。已移除通用表补值，T16 封顶保留缺口，T49 仅显式选择满干劲且仅有一次幸运体质时的回体 20。新口径 16 项脚本及导出复核通过，Rust 需要重验。台服工作人员同训 +2、评价 +5 不另加爱娇，普通卡与塔克保持既有处理。加练治疗有两种结果，不假定概率。
3. [P7](../crates/island-core/src/game/events/experiment/victory.rs) 代码和分项用例已落盘，脚本 8 项及台服主表校验通过。错传日服已拒绝。台服 102902 六卡条件获胜对照，局前指定草地中距 URA 2016、2116、2216。独立复算两档粉丝 238391、264610，T23 赛前 1086、1205。首笔技能 Pt 782，发展 Pt 495 只在带建设的分项测。尚未完成 Release 验收。
4. [S8 离线导出](../scripts/export_dec17_frames.py) 18 项合成测试与 365 份实包核对通过，含 78 行动、5 规划、29 多选和 363 训练预览。待验 Rust 接收与跨语言管道。只读窗口不用于决策。没有接入现场插件、重载或实时监听。
5. 分项验收后再按[回归说明](simulator-validation.md)筛选运行并补最终记录。写回前由独立子代理核对所有更改。P8、P9 和策略仍未开始。

```powershell
$env:CARGO_NET_OFFLINE='true'
$env:CARGO_BUILD_JOBS='1'
$env:RUST_TEST_THREADS='1'
$env:RAYON_NUM_THREADS='1'
cargo fmt --all --check
cargo check --offline --locked --workspace --all-targets
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --release -p island-core --lib -- game::events::experiment::tests:: game::events::experiment::action::tests:: game::roster::tests::taiwan_charm
cargo test --offline --locked --release -p island-cli --test experiment
cargo test --offline --locked --release -p island-core --lib -- game::events::experiment::victory::
cargo test --offline --locked --release -p island-cli --test race_check
cargo test --offline --locked --release -p island-core --lib -- game::restore::offline::
./target/check-tools/bin/deslop-please.exe --lang rust
./target/release/island.exe race-check tests/fixtures/experiment/tw102902.json
python -I -B -X utf8 scripts/export_dec17_frames.py --packets ../test_env/.portable/packets | ./target/release/island.exe frames --day 12
```

跨语言对照应核对终局五维原值 1840/1566/1372/1320/965、粉丝 257872、普通/合宿/岛训成功 36/10/12，以及买技能后 24 Pt。P5 的 4144 Pt 在买技能之前。缺历史不能补零，T7 岛训首次相遇不能提前写入 T7 行动前面板。

## 续接位置

- [模拟器清单](simulator-audit.md)按阶段列出保留的限制。塔克重复事件为 40%，触发后 10% 升干劲，三局 22 次命中只有 1 次能直接判断升档。
- 手动入口按阶段输入已知结果。自动跑局、随机、搜索和配对没有相应输入，T1 即停。不得用实录未来填推演。S8 现场终局有数据但回合帧为零，不能从现有终局包恢复整局。
- [建设阶段](../ARCHITECTURE.md)由 `IslandGame` 驱动。已提交的计划与未结算的评价保存在局面中。建设枚举保留完整顺序与分支。通用帧只有样例决策，不能恢复建设进度。
- [本局实录](run-2026-12-17.md)对应 12 月 17 日台服 T1–78。原始包仅在本机 `../test_env/.portable/packets/`，筛选 `single_mode_pioneer` 从 `22-26-36-076` 的 start 到 `23-12-21-230` 的 finish。常规复查使用 `island replay tests/fixtures/continuous/dec17.json`。旧建设、训练、指令测试和 P5 连续验算共用[回放模块](../crates/island-core/src/game/replay/mod.rs)。原始包和身份信息不入仓。
- [机制稿](mechanism.md)已记录用户指定的常规过线刷新、塔克事件 +20 只覆盖下一游戏回合、额外 PJ 缺席权重 50。五维按两层分别折半后再写入引擎。T56、71 的耗券岛训练均只领一人训练灵感，合宿同格多人仍缺实录。[待办](todo.md)中的其余疑点不要求专门开局。
- S6 的 A–G 与本次调研 A–G 分开编号。S6 已确认的取舍、重伤 30% 分界与原有塔克规则保留。P1 只接确定的固有，P3、P4 缺关键结果时报错，不能用推测的曲线、默认胜利或零奖励代替。详见[数值待核](stubs.md)。
- [二期配对实验](../crates/island-sim/src/bench.rs)只保留历史基线。上游固定版本的 12 份算例与解析产物保存在本机 `target/references/`，复查要显式启用附加测试。
- 首版只支持编入塔克的卡组，按具体卡位区分。游戏期间保持低占用。写回文档前，所有改动和纠错均须交子代理独立复核。

## 开发约束

- 采用 [ADR-0001](adr/已采纳/0001-已采纳-独立剧本仓与引擎边界.md)，避免修改引擎及午式骏大祭仓。
- RACE + D-ARC 保留为候选。用户已要求先不跑 AI，未来另开云机器跑 GA。当前不要启动策略或调参。
- 非必要不使用 SHA256，禁止计算或校验哈希及替代指纹。对拍直接比较实际字节或字段，报告差异。只有用户明确要求，或直接比较确实无法满足需求并已说明原因时例外。交接和后续提示继续保留此要求。
- 每阶段编码前先向用户确认。本次仅授权在本地提交暂停点，未授权推送。
