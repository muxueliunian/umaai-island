"""仅在 --check 使用实录夹具验证序列化后的帧，不参与转换。"""
from collections import Counter

from export_dec17_replay import CAMP, PEOPLE, REVIEW, TRAIN, read_fixture


class FrameError(ValueError):
    """仅允许包含固定字段名、回合或帧序号的可展示错误。"""


def require(ok, message):
    if not ok:
        raise FrameError(message)


def columns(names, shape=int):
    return {name: shape for name in names.split()}


# 结构仅含固定列与数值。元组表示允许的几种形状，列表表示同型数组。
# 不能将实际协议中的任意字典或键当作标量透传，即使其中所有值都是数字。
MAYBE = (int, None)
REQUEST = (
    None, {}, columns("day"), columns("event"), columns("day event choice"),
    columns("day command"), columns("day command program"), dict(day=int, plan=[int]),
)
COMMAND = dict(
    id=int, enabled=bool, level=int, failure=int, partners=[int], hints=[int],
    lower=([int], None), upper=([int], None), vital=MAYBE, development=MAYBE,
)
BASE = dict(
    **columns("scenarioId turn playingState uma pt vital maxVital motivation fans"),
    **columns("cards cardExp stats limits bonds conditions levels enabled disabled training", [int]),
    hints=[[int]], skills=[[int]], aptitudes=columns("ground distance style", [int]),
    tucker=dict(slot=int, appeared=bool, unlocked=bool, step=int),
    commands=[COMMAND], programs=([int], None), raceRestriction=MAYBE,
)
PIONEER = dict(
    **columns("points budget deck targetRacePoints"),
    **columns("thresholds facilities plan planFrom pj house trainingExec", [int]),
    tickets=MAYBE, characters=[[int]], islandGroups=[dict(facility=int, partners=[int])], reviews=[[int]],
)
HISTORY = dict(
    complete=bool, **columns("members ordinarySuccess campSuccess", ([int], None)),
    **columns("islandSuccess meetDay meetCommand unlockDay", MAYBE),
    races=([columns("day program rank")], None),
    specialty=([dict(day=int, target=int, value=int, story=MAYBE)], None),
)
FRAME = dict(
    version=int, seq=int, endpoint=str, phase=str, day=MAYBE, displayOnly=bool, request=REQUEST,
    pending=(dict(**columns("event story choices timing support"), hint=MAYBE), None),
    result=(columns("command state"), columns("story"), None),
    baseGame=(BASE, None), pioneer=(PIONEER, None), history=HISTORY,
)


def fits(item, schema):
    if isinstance(schema, dict):
        return (type(item) is dict and item.keys() == schema.keys()
                and all(fits(item[k], pattern) for k, pattern in schema.items()))
    if isinstance(schema, tuple):
        return any(fits(item, option) for option in schema)
    if isinstance(schema, list):
        return type(item) is list and all(fits(v, schema[0]) for v in item)
    if schema is None:
        return item is None
    return type(item) is schema


def compare(where, actual, expected):
    """按字段指出首差，避免将原始输入写入错误信息。"""
    if type(actual) is not type(expected):
        raise FrameError(f"{where} 类型不符")
    if isinstance(expected, dict):
        require(actual.keys() == expected.keys(), f"{where} 字段不齐")
        for name in expected:
            compare(f"{where}.{name}", actual[name], expected[name])
    elif isinstance(expected, list):
        require(len(actual) == len(expected), f"{where} 数量不符")
        for i, (a, b) in enumerate(zip(actual, expected, strict=True)):
            compare(f"{where}[{i}]", a, b)
    elif actual != expected:
        raise FrameError(f"{where} 与实录不符")


def check_source(frame, record):
    """与当前原始响应对照不在 P5 夹具内的身份、阶段、条件列表和剧情。"""
    kind, query, data = record
    common = data.get(f"single_mode_{kind}_common", data)
    where = f"第 {frame['seq']} 帧"
    compare(where + ".endpoint", frame["endpoint"], kind)
    compare(where + ".request", frame["request"], query)
    b, p = frame["baseGame"], frame["pioneer"]
    c, island = common.get("chara_info"), data.get("pioneer_data_set")
    require(bool(c) == bool(b) and bool(island) == bool(p), f"{where} 角色或剧本段错位")
    if c:
        deck = sorted(c["support_card_array"], key=lambda r: r["position"])
        compare(where + ".turn", b["turn"], c["turn"] - 1)
        compare(where + ".playingState", b["playingState"], c["playing_state"])
        compare(where + ".cardExp", b["cardExp"], [r["exp"] for r in deck])
        conditions = common.get("race_condition_array")
        programs = [r["program_id"] for r in conditions] if conditions is not None else None
        compare(where + ".programs", b["programs"], programs)
        home = common.get("home_info") or {}
        compare(where + ".raceRestriction", b["raceRestriction"], home.get("race_entry_restriction"))
        compare(where + ".commands", [r["id"] for r in b["commands"]],
                [r["command_id"] for r in home.get("command_info_array", [])])
    if island:
        crew = island["evaluation_info_array"]
        identities = [[v["target_id"], v["chara_id"]] for v in crew if v["target_id"] in PEOPLE or v["is_pioneer_team"]]
        compare(where + ".characters", p["characters"], identities)
        compare(where + ".pj", p["pj"], [v["target_id"] for v in crew if v["is_pioneer_team"]])
        compare(where + ".thresholds", p["thresholds"], island["pioneer_info"]["gain_shima_training_pt_array"])
    pending = common.get("unchecked_event_array") or []
    expected = None
    if pending:
        event, = pending
        content = event["event_contents_info"]
        expected = dict(event=event["event_id"], story=event["story_id"], choices=len(content["choice_array"]),
                        timing=event["play_timing"], support=content["support_card_id"],
                        hint=content["tips_training_partner_id"])
    compare(where + ".pending", frame["pending"], expected)


def check_state(where, b, saved):
    compare(where + ".conditions", b["conditions"], [26] if saved["lucky"] else [])
    compare(where + ".skills", b["skills"], [saved["unique"]])
    expected = dict(saved)
    for field in ("stats", "limits"):
        expected[field] = [2 * v - 1200 if v > 1200 else v for v in saved[field]]
    observed = dict(
        stats=b["stats"], limits=b["limits"], pt=b["pt"], vital=b["vital"], max_vital=b["maxVital"],
        fans=b["fans"], motivation=b["motivation"], bonds=b["bonds"], aptitudes=b["aptitudes"],
        hints=b["hints"], unique=b["skills"][0], lucky=int(26 in b["conditions"]),
        outing=[int(b["tucker"]["unlocked"]), b["tucker"]["step"]],
    )
    compare(where, observed, expected)


def check_panel(frame, saved, previews):
    day = frame["day"]
    b, p, h = frame["baseGame"], frame["pioneer"], frame["history"]
    where = f"T{day}.panel"
    check_state(where, b, saved["state"])
    compare(where + ".cardSlots", h["members"][:len(PEOPLE)], list(PEOPLE))
    compare(where + ".extra", sorted(h["members"][len(PEOPLE):]), sorted(t for t in p["pj"] if t >= 1000))
    slot = {target: i for i, target in enumerate(h["members"])}
    commands = {r["id"]: r for r in b["commands"]}
    five = CAMP if CAMP[0] in commands else TRAIN
    places = dict(
        outside=[[slot[id_] for id_ in commands[i]["partners"]] for i in five],
        house=[slot[id_] for id_ in p["house"]],
        marked=sorted({slot[id_] for cmd in commands.values() for id_ in cmd["hints"]}),
    )
    compare(where + ".placement", places, saved["placement"])
    compare(where + ".members", len(slot), saved["members"])
    for name in ("levels", "enabled"):
        compare(f"{where}.{name}", b[name], saved[name])
    for name in ("points", "tickets", "facilities", "plan"):
        compare(f"{where}.{name}", p[name], saved[name])
    if 3101 in b["enabled"]:
        grouped = sorted(id_ for row in p["islandGroups"] for id_ in row["partners"])
        compare(where + ".islandGroups", grouped, sorted(commands[3101]["partners"]))
    compare(where + ".training", b["training"], [r["id"] for r in previews])
    for row in previews:
        cmd = commands[row["id"]]
        actual = {k: cmd[k] for k in row}
        actual["hints"] = [slot[id_] for id_ in cmd["hints"]]
        compare(f"{where}.training[{cmd['id']}]", actual, row)
    return commands


def next_effects(frame, commands, cmd, repeats):
    """从当日同训人头、塔克事件或外出段数复算本局下一游戏回合擅长率。"""
    b = frame["baseGame"]
    tucker = b["tucker"]["slot"] + 1
    targets = set(range(1, len(b["cards"]) + 1)) - {tucker}
    expected = []

    def add(ids, value, story):
        for target in sorted(ids):
            expected.append(dict(day=frame["day"] + 1, target=target, value=value, story=story))

    if cmd in b["training"]:
        partners = set(commands[cmd]["partners"])
        if tucker in partners:
            add(targets & partners, 60, None)
        if frame["day"] in repeats:
            add(targets, 20, 809049032)
    if cmd == 390:
        step = b["tucker"]["step"]
        add(targets, (20, 20, 30, 20, 120)[step], 809049011 + step)
    return expected


def validate(frames):
    recording = read_fixture("continuous/dec17.json")
    days = {r["day"]: r for r in recording["turns"]}
    previews = {r["day"]: r["previews"] for r in read_fixture("training/dec17.json")}
    race_panels = {r["day"]: r for r in read_fixture("race_panels.json")}
    races = [dict(day=r["day"], program=r["program_id"], rank=r["rank"])
             for r in read_fixture("race_results.json")["taiwan"]]
    tucker, = [r for r in read_fixture("tucker.json") if r["date"] == "2026-12-17"]
    repeats = {day for day, _, _, _, hit in tucker["repeat"] if hit}
    totals, phases, choice_states = Counter(), Counter(), Counter()
    boards, plans, reviewed, submitted, ended, commands_seen = [], [], [], [], [], []
    buffs = []
    successes = Counter()
    latest_day = 0
    pending = None
    deck_exp = initial_members = None
    results = []
    for seq, frame in enumerate(frames, 1):
        kind, phase, day = frame["endpoint"], frame["phase"], frame["day"]
        b, p, h = frame["baseGame"], frame["pioneer"], frame["history"]
        q, result = frame["request"], frame["result"] or {}
        require(frame["seq"] == seq and frame["version"] == 1 and frame["displayOnly"], f"第 {seq} 帧头部异常")
        require(h["complete"], f"第 {seq} 帧历史缺失")
        if kind == "check_event":
            require(pending and pending["event"] == q["event"], "事件确认缺少对应的待处理剧情")
            compare(f"第 {seq} 帧.story", result["story"], pending["story"])
        if frame["pending"]:
            pending = frame["pending"]
            expected = "choice" if pending["choices"] > 1 else "event"
            compare(f"第 {seq} 帧.phase", phase, expected)
        elif kind != "get_choice_reward":
            pending = None
        if kind == "race_end":
            results.append(races[len(results)])
        compare(f"第 {seq} 帧.races", h["races"], results)
        phases[phase] += 1
        totals["responses"] += 1
        if p:
            totals["pioneer"] += 1
            if initial_members is None:
                initial_members = p["characters"][:len(PEOPLE)]
            expected = initial_members + [[i, i] for i in p["pj"] if i >= 1000]
            compare(f"第 {seq} 帧.characters", p["characters"], expected)
            executed = [x + y for x, y in zip(h["ordinarySuccess"], h["campSuccess"], strict=True)]
            compare(f"第 {seq} 帧.trainingExec", p["trainingExec"], executed)
        if b:
            totals["baseGame"] += 1
            if deck_exp is None:
                deck_exp = b["cardExp"]
            compare(f"第 {seq} 帧.cardExp", b["cardExp"], deck_exp)
            require(b["scenarioId"] == 11 and b["turn"] + 1 == day, f"第 {seq} 帧剧本或回合异常")
            compare(f"T{day}.uma", b["uma"], recording["uma"])
            compare(f"T{day}.cards", b["cards"], recording["cards"])
            if phase != "action":
                require(not b["training"], f"第 {seq} 帧非行动时出现训练")
            # 新回合第一份人物状态仍未处理所示剧情。评价日用状态 34 的评价前值。
            if day > latest_day:
                if latest_day and "review" not in days[latest_day]:
                    check_end(frame, days[latest_day], ended)
                latest_day = day
        if kind == "start":
            check_state("开局", b, recording["initial"])
        if phase == "checkpoint" or result.get("story") == 501029111:
            check_end(frame, days[day], ended)
        if phase == "choice":
            choice_states[b["playingState"]] += 1
            require(frame["pending"]["choices"] > 1, "未发现多选剧情")
        if phase == "plan":
            require(b["playingState"] == 35 and not frame["pending"] and not p["plan"], "规划窗口异常")
            plans.append([day, p["budget"]])
        # 部分训练响应同时打开下一回合主页，先登记请求当日的实结。
        if kind in ("exec_command", "shima_training_exec", "race_entry"):
            acted = q["day"]
            commands_seen.append(acted)
            compare(f"T{acted}.command", q["command"], days[acted]["command"])
            if "training" in days[acted]:
                saved = days[acted]["training"]
                compare(f"T{acted}.commandResult", result, dict(command=q["command"], state=2))
                check_state(f"T{acted}.training", b, saved["result"])
                compare(f"T{acted}.points", p["points"], saved["points"])
                successes[q["command"]] += 1
                totals["trained"] += 1
                totals["nextDayResponse"] += int(day != acted)
        if phase == "action":
            require(b["playingState"] == 1 and not frame["pending"] and b["commands"], "非行动窗口")
            boards.append(day)
            totals["rawPrograms"] += len(b["programs"])
            compare(f"T{day}.ordinary", h["ordinarySuccess"], [successes[k] for k in TRAIN])
            compare(f"T{day}.camp", h["campSuccess"], [successes[k] for k in CAMP])
            compare(f"T{day}.island", h["islandSuccess"], successes[3101])
            cmds = check_panel(frame, days[day]["panel"], previews.get(day, []))
            totals["previews"] += len(b["training"])
            if day in range(14, 73):
                compare(f"T{day}.programs", b["programs"], race_panels[day]["programs"])
                totals["programs"] += len(b["programs"])
            if not b["training"]:
                require(401 in b["enabled"], f"T{day} 无可见行动")
                totals["raceOnlyWith3101"] += int(3101 in b["enabled"])
            compare(f"T{day}.races", h["races"], [r for r in races if r["day"] < day])
            compare(f"T{day}.specialty", h["specialty"], buffs)
            totals["specialty"] += len(buffs)
            buffs = next_effects(frame, cmds, days[day]["command"], repeats)
            compare(f"T{day}.meetDay", h["meetDay"], tucker["meet"] if day > tucker["meet"] else None)
            compare(f"T{day}.unlockDay", h["unlockDay"], 20 if day >= 20 else None)
        if kind == "planning":
            window = q["day"]
            submitted.append([window, day])
            compare(f"T{window}.plan", p["plan"], days[window]["plan"])
            compare(f"T{window}.planFrom", p["planFrom"], [
                days[window]["panel"]["facilities"][i // 100 - 101] for i in p["plan"]
            ])
        if kind == "check_event":
            totals["events"] += 1
            if result["story"] in REVIEW:
                review_day = q["day"]
                reviewed.append(review_day)
                saved = days[review_day]["review"]
                check_state(f"T{review_day}.review", b, saved["result"])
                compare(f"T{review_day}.review.points", p["points"], saved["points"])
                compare(f"T{review_day}.grade", p["reviews"][-1], [saved["period"], saved["grade"]])
            if result["story"] == 400011111 and q["day"] == 41:
                compare("T41.choice", q["choice"], 2)
        if kind == "check_point":
            require(not b["commands"], "检查点响应不应补造主页")
        if kind == "pioneer_live":
            require(phase == "progress" and b["playingState"] == 38 and len(b["commands"]) == 11, "演出误判")
        if kind == "pioneer_complete":
            require(phase == "event" and frame["pending"]["story"] == 400011109, "结算待处理剧情误判")
        if kind == "finish":
            compare("购买技能后", b["pt"], 24)
            compare("最终赛果", h["races"], races)
            compare("首遇行动", h["meetCommand"], 3101)
            compare("普通训练成功", h["ordinarySuccess"], [5, 7, 8, 8, 8])
            compare("合宿及 URA 训练成功", h["campSuccess"], [4, 1, 0, 1, 4])
            compare("岛训次数", h["islandSuccess"], 12)

    for name, series in (("行动前", boards), ("行动", commands_seen), ("结束", ended)):
        compare(name, series, list(range(1, 79)))
    compare("规划窗口", plans, [[3, 400], [12, 500], [24, 600], [36, 600], [48, 800]])
    compare("规划提交", submitted, [[3, 3], [12, 13], [24, 25], [36, 37], [48, 49]])
    compare("评价会", reviewed, [12, 24, 36, 48, 60])
    compare("多选剧情", dict(choice_states), {1: 19, 5: 10})
    compare("响应阶段", dict(phases), dict(event=173, action=78, race=39, auxiliary=31, choice=29,
                                         plan=5, checkpoint=5, progress=4, finish=1))
    compare("字段核对", dict(totals), dict(responses=365, pioneer=333, baseGame=321, events=201, trained=58,
                                          nextDayResponse=8, previews=363, raceOnlyWith3101=7,
                                          specialty=168, programs=574, rawPrograms=1158))
    return dict(totals, phases=phases, ended=len(ended), reviewed=len(reviewed), races=len(races))


def check_end(frame, saved, ended):
    day = saved["day"]
    ended.append(day)
    check_state(f"T{day}.end", frame["baseGame"], saved["after"])
    compare(f"T{day}.end.points", frame["pioneer"]["points"], saved["points"])
