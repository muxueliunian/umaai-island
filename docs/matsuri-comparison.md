# 无人岛与午式骏大祭进度对照

2026-12-18 · **无人岛已连续回放一局，尚无自主整局或实机策略。** S1 至 S6 的历史结果与[现行 P1 至 P4 输入模式](simulator-validation.md)分开。[P5 验收](p5-validation.md)覆盖单局已知结果。[后续调研](next-research.md)已复核实际插件版本和回合帧缺口。S7 未启动。

本次比较两仓本地代码和随仓默认配置。核对时 `umaai-matsuri/main` 比 `origin/main` 领先 39 个提交、落后 0 个。当时无人岛尚无首次提交，远端无分支。大祭杯的本地功能不能一律按远端主分支或已发布版本理解。

## 能力对照

| 能力 | 午式骏大祭 | 无人岛现状 | 主要差距 |
|---|---|---|---|
| 离线主循环 | 演目、教诲、进度汇报会、合宿、正式演出和 URA | 支持五期建设、训练、评价和已知事件回放。Begin 与 End 均需显式输入 | 未知未来的通用事件与赛果生成尚缺可用模型 |
| 训练与灵感 | 训练分层。灵感按卡片技能数设容量，再用效率系数折算 | 78 张主页、581 个候选、363 个训练预览与 58 次成功实结。分别保存技能组和稀有度 | 563 张卡的固定条件扫描覆盖有限，保留[条件性拒绝](stubs.md)与概率缺口 |
| 事件与赛程 | 固定及随机事件、连续支援剧情、育成马事件、适性合表和特殊赛程 | 已接通用事件、支援连锁、适性和限期目标。14 场实际赛果与 T78 全部 734 技能 Pt 分项回放 | 仍缺触发与赛果模型，无实证的报名、分支和奖励不能自动补齐 |
| 手写基策 | 按局面给训练、外出、教诲和事件选项打分，搜索分支复用手写训练员 | **样例** · [默认训练员](../crates/island-core/src/trainer.rs)按顺序轮转，建设取首项。塔克选项预设，[搜索分支](../crates/island-core/src/game/traits.rs)用随机训练员 | S7 先让当前选择和后续模拟都有可解释、不会递归调用搜索的策略 |
| 规划与筛选 | 教诲分配可先试 120 份，每份 16 次。剔除无有效样本的方案，按搜索分保留前 24，必要时补回有有效样本的手写首选 | **能枚举** · [建设计划](../crates/island-core/src/game/construction/plan.rs)保留顺序和路线。二期三份清单做过短程配对 | 缺五个窗口的候选排序、预算控制和后续窗口策略。筛选要测漏选率及耗时 |
| 搜索与风险 | 默认 RACE 目标预算 8,192，D-ARC 按条件重排，SAU 默认关 | 历史演示预算每候选 64 次。当前入口缺实录时停下，不生成样本 | 保留 RACE + D-ARC 备选，未来需按岛上目标独立标定 |
| 实机回合帧写出 | 本机检出的插件源码有 `baseGame + festa` 写出路径 | **前置缺口** · 本机检出的插件源码将终局和回合帧分开，未找到 Pioneer 回合帧写出路径 | 已核对 S8 本机插件包 2026.11.15，终局局包回合帧为零。待补齐剧本 11 响应适配、上限和专属状态 |
| 在线还原与建议 | 专属帧还原、持续监听、候选分与样本数、终端和 JSON 输出、训练验算 | **样例且有退出问题** · [还原](../crates/island-core/src/game/restore/mod.rs)固定在行动阶段，无建设状态。[建议](../crates/island-ai/src/lib.rs)为轮转样例，实时取帧超时即退出 | 区分空闲与回放结束。恢复阶段、计划、券、人员、友人及待结算状态，缺关键字段时拒绝推荐 |
| 整局验证与复盘 | 有整局基线、测卡、扫参、局包复盘和性能工具。两档基线各记录手写 100 局、搜索 10 局 | **S6 历史实验** · [二期配对](s6-validation.md)为一个卡组、1,024 组样本，止于 T24。另有实录分项回放 | S9 补多卡组、独立种子的 T78 终局分布、过线率、失败率与决策耗时 |
| 工程与发布 | 启动器接程序、AI 数据、小黑板数据和插件四个频道。仍有 Windows 安装流程待实测 | **本地可运行** · [CI 配置](../.github/workflows/ci.yml)已存在，远端未跑。[启动器](../crates/island-launcher/src/main.rs)仅支持版本查询 | 后续再验收打包、启动和更新。当前可用的是仓内 Release 命令 |

两仓都接入引擎的 `FlatSearch`，均未提供截断叶估值。无人岛需要先解决未知剧情与赛果来源，才能评估后续规划和风险分配。

## 两个容易高估的入口

### 1. 有搜索命令，尚无整局规划搜索

[通用配置](../data/ai_config.toml)中的 `search_n = 1024` 与命令行示例预算 64 分开。之前的 7 个候选各 64 个样本是 S6 模式的历史输出。这一预算只够[引擎 RACE](../umaai_next/crates/umasim/src/search/flat_search/race.rs)首轮，当前不能把它作为完整策略基准。

| 计划窗口 | T3 | T12 | T24 | T36 | T48 | 合计 |
|---|---:|---:|---:|---:|---:|---:|
| [实录局面可提交的清单](../crates/island-core/src/game/replay/commands.rs) | 180 | 180 | 768 | 240 | 480 | 1,848 |
| 每份首轮试 64 次的估算 | 11,520 | 11,520 | 49,152 | 15,360 | 30,720 | 118,272 |

估算固定上述五个局面，不预筛，只计首轮尝试次数。[五项 Lv2、海之家未建、预算 800 的合成局面](../crates/island-core/src/game/construction/plan.rs)单窗有 14,280 份有序清单，按同样口径为 913,920 次。以上均未执行全量搜索，实际换计划会改变后续候选数。大祭杯的筛选方法值得对照，筛选宽度需按无人岛单独验证。

### 2. 能读回放，尚不能持续服务实机

在隔离目录使用已有 Release 程序和[合成回放](../tests/fixtures/replay/)，没有连接游戏客户端。

| 检查 | 结果 |
|---|---|
| `island online --root tests/fixtures/replay` | 依次输出握手、异剧本错误、目标比赛建议、终局。错误帧后能继续读回放 |
| 多候选通用帧 | 用 `game1_turn32.json` 改为 102902 和[本局六卡](s6-validation.md)，仅另改零基 `turn` 为 0、2、6、12。四个独立输入均为五训、休息和普通外出共 7 项。依次选训练 0、2、1、2，来源为 `demo`，样本数 0，候选分均为 `null` |
| 实时目录为空 | 建立 `.portable/PluginData/SendGameStatusPlugin/` 后以其游戏根启动，只握手即正常退出 |
| 实时目录预放一帧 | 将合成 `game1_turn32.json` 作为 `thisTurn.json`，本次读到一条建议，随后正常退出 |

[引擎通道](../umaai_next/crates/umaai/src/protocol/channel.rs)在实时模式以 `None` 表示本次等待没有新帧，在回放模式表示结束。[岛端循环](../crates/island-cli/src/main.rs)对两种情况都退出。50 毫秒为单次取帧的等待上限。前述四个独立通用输入不携带建设阶段或库存，不能用来判断实机 T3 是否正在规划或 T7 有没有券。

## 模拟器补全后的验收

| 阶段 | 建议验收点 |
|---|---|
| S7 手写基策与搜索 | 先让手写策略独立跑完五期至 T78，再让搜索分支复用它。分别验证固定优先级和路线、同路线完整清单以及各设施独立路线，记录筛选漏选与耗时。已提交计划保持锁定 |
| S8 在线 | 验证写出端和消费端同一帧的阶段、设施、顺序、券、人员、合法动作一致。启动空闲或帧间隔超过 50 毫秒仍可收下一帧，坏帧后恢复。搜索结果与样例或回退要能区分 |
| S9 整局验收 | 按相同起局条件、相同信息范围和成对种子，对照手写、RACE 和 RACE + D-ARC。按卡组列出 T78 均值、P50/P90/P95、过线率、失败率和耗时，另用独立种子及留出卡组复核 |

S7、S9 尚未启动，S8 已进入[离线验收](handoff.md)。S6 的 120 项验证是旧阶段记录。现行回归的筛选和结果见[分项验收](simulator-validation.md)。

## 对照依据

以下是本机其他仓库的相对路径。使用检出代码和现有记录，未重跑大祭杯基准。实际插件与本地源码版本不同，详见[S8 调研](next-research.md)。

- `umaai-matsuri` 的 `crates/matsuri-core/src/game/` 下，`stage.rs`、`event.rs`、`settle.rs`、`train.rs`、`mod.rs` 分别覆盖推进、事件、比赛、灵感与适性。样本限制见 `docs/stubs.md`。
- 大祭杯 `data/matsuri_config.toml`、`crates/matsuri-core/src/{trainer.rs,search.rs,search/game.rs,search/trainer.rs}`、`crates/matsuri-cli/src/{main.rs,online.rs}` 可核对默认值、手写策略、筛选和搜索入口。SAU 取舍见 `docs/race_sau.md`。
- 大祭杯 `crates/matsuri-ai/src/{frame.rs,online.rs,session.rs,output.rs}`、`docs/online_protocol.md`、`benchmark/baselines/`、`benchmark/README.md`、`docs/release.md` 和 `docs/handoff.md` 可核对在线流程、基线、发布能力和待测项目。
- `SendGameStatusPlugin` 本机 `master` 的 `Class1.cs`、`Analyzers/FestaAnalyzers.cs`、`CheckEventContext.cs`、`GameStatusSend_Base.cs`、`GameGlobal.cs`、`GameStatusSend_GameEnd.cs` 分别用于核对响应注册、剧本快照、基础段构造、上限和终局写出。通用终局与本地原始响应均不能替代实时回合帧。
