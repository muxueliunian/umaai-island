# 无人岛实录对拍协议

`island-tools audit-capture --input <文件或目录>` 只读核对行动前面板和赛果粉丝。UTF-8 的 `.json` 放一局对象，`.jsonl` 每个非空行放一局完整对象。可只采一回合，允许跳日。输入目录会递归扫描这两种文件。每局独立，行间不继承字段。无需提供随机种子、未来轨迹或内部事件队列。

## 一局与一个行动日

除标为可选的记录外，以下键必填。数值均用 JSON 整数，五维数组依次为速、耐、力、根、智。

| 一局的键 | 类型和取值 |
|---|---|
| `server` | 字符串，严格为 `"jp"` 或 `"tw"`，无默认值 |
| `scenario_id`、`uma_id` | 无人岛固定 11，育成马用衣装 ID |
| `cards` | 六个正整数，按编组槽位记录卡号 × 10 + 突破档（0–4）。本服缺卡时报错 |
| `card_levels`（可选） | 与 `cards` 逐槽对应的六个整数，整局共用。各槽为 1 至当前突破档等级上限。省略时逐槽取该档满级，显式 `null`、缺槽或越界均报错 |
| `inherit` | 对象，`blue_count` 为五项蓝因子数，`extra_count` 为五维和技能 Pt 共六项继承加值 |
| `turns` | 非空行动日对象数组，按游戏回合递增 |

R、SR、SSR 零突上限依次为 Lv20、25、30，每突增加 5 级。例如 `200730` 表示零突 20073，实测 Lv15 就在同槽填 `15`，省略整组等级会按 Lv25 计算。等级决定本服训练词条、固有解锁和粉丝加成。

行动日的 `turn` 取 1–78，即游戏回合 T。只在引擎内部换成零基回合。`stage` 固定为 `"Train"`，表示选择指令的时点，含比赛、休息和外出。建设计划不占行动日。每帧同时记录 `before`、`after`、`action`、`context` 和 `panels`。

`action` 是实际执行的指令号。普通五训依次为 101、105、102、103、106，岛合宿为 3601–3605，岛训练为 3101。其余为休息 701、普通外出 301、塔克外出 390、无人岛外出 3606、保健室 801、比赛 401。T37–40、T61–64、T73–78 采用岛合宿指令，强制比赛日仍跑比赛。

### 行动前后状态

`before` 取展示面板时的状态，`after` 取同次行动结算后、下一回合开始前的观测。两者结构相同。即使实结含事件奖励，也只用 `before` 和 `context` 复算训练。

| 键 | 单位和顺序 |
|---|---|
| `five_status`、`five_status_limit` | 各五项非负原值，当前值不超过上限。原值 x 超过 1200 时显示为 1200 + ⌊(x−1200)/2⌋，仅凭显示值无法确定原值奇偶 |
| `vital`、`max_vital`、`motivation` | 当前体力 0 至体力上限、体力上限、干劲 1–5 |
| `skill_pt`、`fans` | 剩余技能 Pt 和累计粉丝，非负 |
| `construction.period` | 当前期 1–5 或 `null`。行动前 T1–12 计第一期（T3 启动建设），之后每 12 回合一期，T61 起为 `null` |
| `construction.facilities` | 五种训练设施和海之家共六个已生效状态 ID，保留路线。未建时依次为 10100、10200、10300、10400、10500、10600 |
| `construction.points`、`construction.tickets` | 本期发展 Pt 为非负整数，岛训券库存 0–3 |
| `construction.last_result` | 尚未评价填 `null`，否则填最近已结算的 `[期次, 档位]`，1 为好评、2 为大好评。评价日行动前仍用上次结果，行动后可取发奖前或发奖后状态，期次须和已结算结果一致 |

### 面板与复算条件

`context` 是本回合共用的行动前条件。除特别说明外，六项数组均按卡组槽位排列。跨回合计数可从前序实录累计。确实无法还原时填整个 `context: null`，禁止用零猜测未知值。

| 键 | 类型和含义 |
|---|---|
| `training_levels` | 五项已含评价加成的有效训练等级 1–5，岛合宿均为 5 |
| `bonds`、`hints` | 六项牵绊 0–100、六个布尔值表示灵感标记 |
| `group_buff_active` | 含团体卡时必填布尔值，表示行动前团体效果是否激活。仅在确认未激活时填 `false`，状态未知则填整个 `"context":null` 跳过面板。无团体卡可省略，填 `true` 报错 |
| `friend_counts` | 六项 0–5。对已解锁、按友情次数叠加的固有，累计该卡自身触发且成功的友情训练次数，最多五次，排除岛训练。无此固有填 0 |
| `learned_skills` | 三项非负整数，依次为已学速度、加速、回复技能数，排除灵感 |
| `trainer_bias` | 两组失败率偏移之和，单位为百分点。组 6 的状态 6、10、11 分别为 +2、−2、−5，组 10 的状态 12、13 分别为 +2、−2。每组至多一项，缺席为 0。可传 −7、−5、−4、−3、−2、0、2、4 |
| `seats` | 五训及海之家共六格。每格为 `{"cards":[0,3],"pj":1}` 这样的对象。`cards` 列出在场支援卡的零基槽号 0–5，`pj` 为额外 PJ 人数，排除理事长和记者。每格最多五人，同格槽号不可重复，允许跨格分身。未建成的海之家必须为空，空格用空数组和 0 |

`panels` 是实测对象数组。每条含 `command_id`、五项展示增量 `five_status`、技能 Pt 增量 `skill_pt`、成功时未按上限截断的有符号体力变化 `vital`、失败百分数 `failure_rate`（0–100）及成功所得发展 Pt `development`。五维与技能 Pt 取主页层和剧本追加层各自换算后的展示值之和。失败实结不改成功预览。

- 完整快照含当日五训各一次。T3–72 非合宿日如持券且主页开放岛训练，另录 3101。特殊主页禁用时可以只有五训。
- 没有训练面板时填 `panels: null`。缺少单项读数时舍弃该条，缺少已展示的岛训练时整组填 `null`。条件或面板为 `null`、五训不齐、实际选择 3101 却缺该面板时，`skipped_frames` 加一，赛果仍独立统计。提供的条件即使在跳过时也要校验。
- 缺必填键、非法服别、错剧本、错误类型或数组长度、越界值、重复指令或指令与训练模式冲突均属输入错误，应报错。例如 `"panels":null` 跳过面板，省略 `panels` 键、`"server":null` 或 `"failure_rate":101` 则报错。

## 可选记录与统计

可选记录缺失时省略对应键，提供时须为完整对象。

- 比赛可附 `race_result` 对象，含 `program_id`（单人育成赛历 ID）、`grade`（主表 `race.grade` 原值，G1/G2/G3 分别为 100/200/300，公开赛与 Pre-OP 用 400/700，其余沿用该场原编号，不填自选档位 1–4）、`rank`（从 1 开始）、`fans_gained`（该场实得新增粉丝）。仅限行动 401，按所属服赛历核对档位和名次范围，不推断报名资格。实测名次只用于范围校验和头名分组。
- `tucker_event` 记录整数事件号 `event_id` 和从 1 开始的选项 `choice`。`rest_outcome` 记录实得体力变化 `vital`。两项仅存证。
- 每局按服别独立建局，台服在复算和查询赛历前调用 `use_taiwan_training()`。两服分开汇总。禁止用台服专属面板覆盖日服默认常数，或把实测面板、行动后状态当作预测输入。
- `race_fans_preview` 按本服赛历、当日目标、衣装适性和卡组等级[估算名次与粉丝](stubs.md#赛程与粉丝)。单帧未记录的目标分支和适性变化无法还原。`fans_gained` 汇总所有赛果，`fans_gained_winners` 仅统计实测 `rank = 1` 的子集，两组使用同一次预测。
- 五维逐维、技能 Pt、体力、失败率和发展 Pt 各按面板计数，九项中至少一项不符时 `mismatched_panels` 加一，同一面板只计一次。粉丝按赛果计数。每项报告样本数、绝对误差均值（MAE，即 Σ|预测−实测| / 样本数）和最大绝对误差。失败率误差单位为百分点。输出键依次为 `n`、`mae`、`max`。零样本表示未覆盖，后两项为 `null`。

## 结构示例

将下方 JSON 单独保存为 `logs/capture.json`，在仓根运行 `./target/release/island-tools.exe audit-capture --input logs/capture.json`。这是构造的单回合日服样本，训练各项应各计五个样本，赛果粉丝零样本。面板值仅演示格式，允许复算有误差。

```json
{
  "server":"jp","scenario_id":11,"uma_id":100101,
  "cards":[302424,302464,302484,302564,302574,302644],
  "card_levels":[50,50,50,50,50,50],
  "inherit":{"blue_count":[15,3,0,0,0],"extra_count":[0,30,0,0,30,30]},
  "turns":[{
    "turn":1,"stage":"Train","action":101,
    "before":{
      "five_status":[200,120,100,90,110],"five_status_limit":[2400,2000,2000,2000,2200],
      "vital":100,"max_vital":100,"motivation":3,"skill_pt":120,"fans":0,
      "construction":{"period":1,"facilities":[10100,10200,10300,10400,10500,10600],"points":0,"tickets":0,"last_result":null}
    },
    "context":{
      "training_levels":[1,1,1,1,1],"bonds":[20,20,20,20,20,20],
      "friend_counts":[0,0,0,0,0,0],"learned_skills":[0,0,0],"trainer_bias":0,
      "hints":[false,false,false,false,false,false],
      "seats":[{"cards":[0],"pj":0},{"cards":[1],"pj":0},{"cards":[2],"pj":0},
               {"cards":[3],"pj":0},{"cards":[5],"pj":0},{"cards":[],"pj":0}]
    },
    "panels":[
      {"command_id":101,"five_status":[12,0,5,0,0],"skill_pt":5,"vital":-20,"failure_rate":0,"development":0},
      {"command_id":105,"five_status":[0,10,0,5,0],"skill_pt":5,"vital":-20,"failure_rate":0,"development":0},
      {"command_id":102,"five_status":[0,5,10,0,0],"skill_pt":5,"vital":-20,"failure_rate":0,"development":0},
      {"command_id":103,"five_status":[4,0,4,10,0],"skill_pt":5,"vital":-20,"failure_rate":0,"development":0},
      {"command_id":106,"five_status":[4,0,0,0,10],"skill_pt":5,"vital":5,"failure_rate":0,"development":0}
    ],
    "after":{
      "five_status":[212,120,105,90,110],"five_status_limit":[2400,2000,2000,2000,2200],
      "vital":80,"max_vital":100,"motivation":3,"skill_pt":125,"fans":0,
      "construction":{"period":1,"facilities":[10100,10200,10300,10400,10500,10600],"points":0,"tickets":0,"last_result":null}
    }
  }]
}
```
