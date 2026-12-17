#!/usr/bin/env python3
"""台服 12 月 17 日单局离线帧。默认逐响应输出脱敏 JSONL，--check 在内存中对照夹具。

每帧只使用该响应、配对请求和已观察的前缀。baseGame.turn 从 0 起，day 从 1 起。
人物、设施和指令引用游戏内编号。用于状态核对，不能直接当成在线建议或未来输入。
"""
import argparse
import json
import sys
from itertools import tee
from pathlib import Path

# 以 python -I 运行时只加入本仓脚本目录。
sys.path.insert(0, str(Path(__file__).resolve().parent))
from export_dec17_replay import ATTR, CAMP, CARDS, FIRST, LAST, PEOPLE, TRAIN, aptitudes, packet
from validate_dec17_frames import FRAME, REQUEST, FrameError, fits, require

ACTIONS = ("exec_command", "shima_training_exec", "race_entry")
AUXILIARY = ("get_choice_reward", "factor_order_load", "factor_select")
PHASES = ("action", "plan", "choice", "event", "checkpoint", "race", "progress", "auxiliary", "finish")
ENDPOINTS = ACTIONS + AUXILIARY + (
    "start", "change_short_cut", "check_event", "planning", "check_point", "race_start",
    "race_end", "race_out", "pioneer_live", "pioneer_complete", "gain_skills", "finish",
)


def ordered_plan(rows):
    ordered = sorted(rows, key=lambda r: r["priority"])
    for priority, row in enumerate(ordered, 1):
        require(row["priority"] == priority, "计划优先级缺失或重复")
        require(row["target_state_id"] // 100 == row["facility_id"], "设施和目标不一致")
    return ordered


def request(kind, data):
    """只读取当前请求的游戏字段。请求头、用户标识和后续选项不进入帧。"""
    common = data.get(f"single_mode_{kind}_request_common", data)
    if kind == "get_choice_reward":
        return dict(event=data["event_id"])
    if kind == "factor_order_load":
        return {}
    q = dict(day=common["current_turn"])
    if kind == "check_event":
        q.update(event=common["event_id"], choice=common["choice_number"])
    elif kind == "planning":
        q.update(plan=[r["target_state_id"] for r in ordered_plan(data["planning_info_array"])])
    elif kind == "race_entry":
        q.update(command=401, program=common["program_id"])
    elif kind == "shima_training_exec":
        q.update(command=3101)
    elif kind == "exec_command":
        # 友人外出使用 command_id=0、command_group_id=390。
        q.update(command=common["command_id"] or common["command_group_id"])
    return q


def packets(root):
    pending = None
    seen = set()
    for path in sorted(root.glob("26-12-17 2*single_mode_pioneer-*.msgpack")):
        if not FIRST <= path.name[:21] <= LAST:
            continue
        prefix, kind = path.stem.split("-single_mode_pioneer-")
        require(kind in ENDPOINTS, "记录中出现未支持的端点")
        # 配对标识来自抓包文件名，仅在内存中比对，不作为帧字段或诊断输出。
        key = prefix[22:-1]
        require(prefix[21:22] == "-" and len(key) == 32 and key.isascii() and key.isalnum(), "请求标识无效")
        if prefix.endswith("Q"):
            require(pending is None, "前一个请求缺少响应")
            require(key not in seen, "请求标识重复")
            pending = (kind, key, request(kind, packet(path)))
        else:
            require(prefix.endswith("R"), "无法识别请求或响应")
            if pending is None:
                require(kind == "start" and not seen, "缺少与响应配对的请求")
            else:
                require(pending[:2] == (kind, key), "请求和响应标识或端点不匹配")
            seen.add(key)
            yield kind, pending[2] if pending else None, packet(path)["data"]
            pending = None
    require(pending is None, "最后一个请求缺少响应")


def raw(value):
    return value + max(0, value - 1200)


def index(rows, key):
    by_id = {r[key]: r for r in rows}
    require(len(by_id) == len(rows), f"重复的 {key}")
    return by_id


def numbers(values):
    require(fits(values, [int]), "协议数组包含非数值")
    return list(values)


def flag(value):
    require(type(value) is int and value in (0, 1), "协议标志无效")
    return bool(value)


def command_rows(home, island):
    if not home:
        return []
    bonus = index(island["command_info_array"], "command_id") if island else {}
    points = index(island["pioneer_point_gain_info_array"], "command_id") if island else {}
    commands = []

    def params(item):
        return {k: v["value"] for k, v in index(item["params_inc_dec_info_array"], "target_type").items()}

    def gains(p):
        return [p.get(key, 0) for key in (1, 2, 3, 4, 5, 30)]

    for cmd, row in index(home["command_info_array"], "command_id").items():
        lower = params(row)
        commands.append(dict(
            id=cmd, enabled=flag(row["is_enable"]), level=row["level"], failure=row["failure_rate"],
            partners=numbers(row["training_partner_array"]), hints=numbers(row["tips_event_partner_array"]),
            lower=gains(lower) if lower else None, upper=gains(params(bonus[cmd])) if cmd in bonus else None,
            vital=lower.get(10), development=points[cmd]["gain_num"] if cmd in points else None,
        ))
    return commands


def base_game(common, island):
    c = common.get("chara_info")
    if not c:
        return None
    require(c["scenario_id"] == 11 and c["card_id"] == 102902, "不是本局剧本或育成马")
    require(1 <= c["turn"] <= 78, "回合越界")
    deck = sorted(c["support_card_array"], key=lambda r: r["position"])
    codes = [r["support_card_id"] * 10 + r["limit_break_count"] for r in deck]
    require(codes == CARDS and [r["position"] for r in deck] == list(range(1, 7)), "卡组与本局不符")
    persons = index(c["evaluation_info_array"], "target_id")
    require(set(PEOPLE) <= persons.keys(), "角色段缺少基础人头")
    slot, = [i for i, r in enumerate(deck) if r["support_card_id"] in (30257, 10128)]
    if island:
        crew = index(island["evaluation_info_array"], "target_id")
        require(slot + 1 in crew and crew[slot + 1]["chara_id"] == 9049, "塔克槽位与人头不符")
    friend = persons[slot + 1]
    levels = index(c["training_level_info_array"], "command_id")
    home = common.get("home_info")
    if home:
        require(type(home["race_entry_restriction"]) is int, "主页比赛限制字段异常")
    commands = command_rows(home, island)
    return dict(
        scenarioId=c["scenario_id"], turn=c["turn"] - 1, playingState=c["playing_state"],
        uma=c["card_id"], cards=codes, cardExp=[r["exp"] for r in deck],
        stats=[raw(c[k]) for k in ATTR], limits=[raw(c["max_" + k]) for k in ATTR],
        pt=c["skill_point"], vital=c["vital"], maxVital=c["max_vital"], motivation=c["motivation"],
        fans=c["fans"], bonds=[persons[t]["evaluation"] for t in PEOPLE], aptitudes=aptitudes(c),
        hints=sorted([h["group_id"], h["rarity"], h["level"]] for h in c["skill_tips_array"]),
        skills=[[r["skill_id"], r["level"]] for r in c["skill_array"]],
        conditions=numbers(c["chara_effect_id_array"]), levels=[levels[k]["level"] for k in TRAIN],
        tucker=dict(slot=slot, appeared=flag(friend["is_appear"]), unlocked=flag(friend["is_outing"]),
                    step=friend["story_step"]),
        commands=commands, enabled=sorted(r["id"] for r in commands if r["enabled"]),
        programs=[r["program_id"] for r in common["race_condition_array"]]
        if common.get("race_condition_array") is not None else None,
        raceRestriction=home["race_entry_restriction"] if home else None,
        disabled=numbers(home["disable_command_id_array"]) if home else [],
    )


def pioneer(island):
    if not island:
        return None
    info = island["pioneer_info"]
    plan = ordered_plan(island["planning_info_array"])
    facilities = index(island["facility_info_array"], "facility_id")
    training = index(island["training_exec_info_array"], "base_command_id")
    shima = island["shima_training_info"] or {}
    groups = index(shima.get("shima_training_partner_info_array", []), "facility_id")
    crew = island["evaluation_info_array"]
    return dict(
        points=info["pioneer_pt"], budget=info["planning_cost"], deck=info["deck_id"],
        thresholds=numbers(info["gain_shima_training_pt_array"]), tickets=shima.get("remain_num"),
        targetRacePoints=info["target_race_gain_pioneer_point"],
        facilities=[facilities[k]["state_id"] for k in range(101, 107)],
        plan=[r["target_state_id"] for r in plan], planFrom=[r["prev_state_id"] for r in plan],
        pj=[r["target_id"] for r in crew if flag(r["is_pioneer_team"])],
        characters=[[r["target_id"], r["chara_id"]] for r in crew if r["target_id"] in PEOPLE
                    or r["is_pioneer_team"]],
        house=numbers(groups.get(106, {}).get("training_partner_id_array", [])),
        islandGroups=[dict(facility=k, partners=numbers(r["training_partner_id_array"]))
                      for k, r in groups.items()],
        trainingExec=[training[k]["exec_count"] for k in TRAIN],
        reviews=sorted([r["check_point_type"], r["result_state"]] for r in island["check_point_info_array"]),
    )


def event_info(common):
    events = common.get("unchecked_event_array")
    require(events is None or type(events) is list, "待处理事件结构无效")
    if not events:
        return None
    require(len(events) == 1, "出现本局未覆盖的并发待处理事件")
    event = events[0]
    body = event["event_contents_info"]
    require(type(body["choice_array"]) is list, "选项结构无效")
    return dict(event=event["event_id"], story=event["story_id"], choices=len(body["choice_array"]),
                timing=event["play_timing"], support=body["support_card_id"], hint=body["tips_training_partner_id"])


def classify(kind, base, pending):
    if pending:
        return "choice" if pending["choices"] > 1 else "event"
    if kind in AUXILIARY:
        return "auxiliary"
    if kind == "finish":
        return "finish"
    if not base:
        return "race" if kind == "race_start" else "progress"
    state = base["playingState"]
    if state == 1 and base["commands"]:
        return "action"
    return {2: "race", 4: "race", 34: "checkpoint", 35: "plan"}.get(state, "progress")


def has_action_panel(base):
    """这局的行动窗口是完整普通五训、完整合宿五训或仅比赛。"""
    slots = set(TRAIN + CAMP)
    present = {r["id"] for r in base["commands"]} & slots
    enabled = set(base["enabled"]) - set(base["disabled"])
    if not present:
        return enabled == {401}
    if present not in (set(TRAIN), set(CAMP)):
        return False
    # 有的目标赛保留五条禁用训练和一个错误启用的 3101。
    return (enabled & slots) == present or enabled - {3101} == {401}


def visible_training(base, island):
    # 目标赛时即使 3101 报启用也不开放。这里仅过滤面板，不判定完整报名资格。
    ids = set(base["enabled"]) - set(base["disabled"])
    ordinary = [cmd for cmd in TRAIN + CAMP if cmd in ids]
    if 3101 in ids and any(cmd in TRAIN for cmd in ordinary) and (island["tickets"] or 0) > 0:
        ordinary.append(3101)
    return ordinary


def next_kinds(kind, phase, base):
    """只匹配该局出现过的转移，用来识别前缀缺口。"""
    fixed = {
        "start": "change_short_cut", "get_choice_reward": "check_event", "race_start": "race_end",
        "gain_skills": "factor_order_load", "factor_order_load": "factor_select", "factor_select": "finish",
    }
    if kind in fixed:
        return (fixed[kind],)
    if phase == "action":
        return ACTIONS
    transitions = {"choice": "get_choice_reward", "event": "check_event", "plan": "planning",
                   "checkpoint": "check_point"}
    if phase in transitions:
        return (transitions[phase],)
    states = {2: "race_start", 4: "race_out", 39: "pioneer_live", 38: "pioneer_complete", 5: "gain_skills"}
    return (states.get(base["playingState"]),) if base else ()


class History:
    """只跨响应累积当前局已观察到的事实。发现缺口即停止提供派生历史。"""

    def __init__(self):
        self.complete = True
        self.expected = ("start",)
        self.day = None
        self.pending = None
        self.members = list(PEOPLE)
        self.ordinary = [0] * 5
        self.camp = [0] * 5
        self.island = 0
        self.actions = 0
        self.last_command = None
        self.offered = ()
        self.meet = self.meet_command = self.unlock = None
        self.entry = None
        self.races = []
        self.effects = []

    def action(self, kind, q, common):
        cmd = q["command"]
        require(cmd in self.offered, "行动与上一张主页不符")
        if kind == "race_entry":
            require(self.entry is None and q["program"] == common["chara_info"]["race_program_id"],
                    "报名场次不一致")
            self.entry = (q["day"], q["program"])
        else:
            result = common["command_result"]
            require(result["command_id"] == cmd, "行动请求和响应不一致")
            if result["result_state"] == 2:
                if cmd in TRAIN:
                    self.ordinary[TRAIN.index(cmd)] += 1
                elif cmd in CAMP:
                    self.camp[CAMP.index(cmd)] += 1
                elif cmd == 3101:
                    self.island += 1
        self.actions += 1
        require(self.actions == q["day"], "行动回合不连续")
        self.last_command = cmd

    def update(self, kind, q, common, frame):
        day, base, island = frame["day"], frame["baseGame"], frame["pioneer"]
        if kind not in self.expected or (q is None and kind != "start"):
            self.complete = False
        if not base and kind not in (*AUXILIARY, "race_start"):
            self.complete = False
        if not island and kind not in (*AUXILIARY, "finish"):
            self.complete = False
        if q and "day" in q and q["day"] != self.day:
            self.complete = False
        if not self.complete:
            return
        if day is not None:
            require(day == 1 if self.day is None else day in (self.day, self.day + 1), "响应回合异常")
            self.day = day
        story = None
        if kind in ACTIONS:
            self.action(kind, q, common)
        elif kind == "planning":
            require(q["plan"] == island["plan"], "计划请求与已生效的目标顺序不一致")
        elif kind in ("race_start", "race_end"):
            if self.entry is None:
                self.complete = False
                return
            entry_day, program = self.entry
            require(entry_day == q["day"], "比赛回合和报名信息不符")
            if kind == "race_start":
                require(common["race_start_info"]["program_id"] == program, "开赛场次和报名信息不符")
            else:
                self.finish_race(common, program)
                self.entry = None
        elif kind in ("check_event", "get_choice_reward"):
            require(self.pending and q["event"] == self.pending["event"], "事件请求错位")
            if kind == "check_event":
                story = self.pending["story"]
                count = self.pending["choices"]
                if count > 1:
                    require(1 <= q["choice"] <= count, "多选剧情选项越界")
                else:
                    # 本局唯一例外，T3 建设说明没有选项行，实际请求为 2。
                    special = (q["day"], q["event"], story, count) == (3, 211029, 400011001, 0)
                    require(q["choice"] == (2 if special else 0), "无多选剧情的请求选项不符")
                frame["result"] = dict(story=story)
                if story == 809049001:
                    self.meet, self.meet_command = q["day"], self.last_command
                if story == 809049004 and base["tucker"]["unlocked"]:
                    self.unlock = q["day"]
        if island:
            # 评价后新加入的 PJ 在下一张面板会重新排序，不能重排已有槽位。
            self.members.extend(sorted(t for t in island["pj"] if t >= 1000 and t not in self.members))
        self.effects = [r for r in self.effects if r["day"] >= self.day]
        for row in common.get("gain_partner_support_effect_array") or []:
            for effect in row["effect_array"]:
                require(effect["effect_type"] == 19, "遇到未知的支援效果")
                self.effects.append(dict(day=q["day"] + 1, target=row["training_partner_id"],
                                         value=effect["effect_value"], story=story))
        if base:
            self.pending = frame["pending"]
            if frame["phase"] == "action":
                other = set(base["enabled"]) - set(base["disabled"]) - set(TRAIN + CAMP + (3101,))
                self.offered = other.union(base["training"])
        self.expected = next_kinds(kind, frame["phase"], base)

    def finish_race(self, common, program):
        rows = common["race_history"]
        races = [dict(day=r["turn"], program=r["program_id"], rank=r["result_rank"]) for r in rows]
        require(races and races[:-1] == self.races and races[-1]["day"] == self.day, "赛果历史错位")
        require(races[-1]["program"] == program == common["chara_info"]["race_program_id"],
                "赛果场次和报名信息不符")
        others = rows[-1].get("npc_count")
        require(type(others) is int and 0 <= others < 18, "赛果缺少实际出赛人数或人数无效")
        require(1 <= races[-1]["rank"] <= others + 1, "赛果名次越界")
        self.races = races

    def snapshot(self):
        return dict(
            complete=self.complete, members=self.members.copy() if self.complete else None,
            ordinarySuccess=self.ordinary.copy() if self.complete else None,
            campSuccess=self.camp.copy() if self.complete else None,
            islandSuccess=self.island if self.complete else None,
            meetDay=self.meet if self.complete else None, meetCommand=self.meet_command if self.complete else None,
            unlockDay=self.unlock if self.complete else None,
            races=[r.copy() for r in self.races] if self.complete else None,
            specialty=[r.copy() for r in self.effects] if self.complete else None,
        )


def frames(records):
    """按请求与响应对生成版本 1 帧，保留没有主页、没有角色和没有剧本段的响应。"""
    history = History()
    identity = None
    for seq, (kind, q, data) in enumerate(records, 1):
        require(kind in ENDPOINTS, "出现未知端点")
        require(fits(q, REQUEST), "请求列或数值类型异常")
        common = data.get(f"single_mode_{kind}_common", data)
        island = data.get("pioneer_data_set")
        if common.get("chara_info"):
            # 局号只在内存中判断串局，不进入帧或错误消息。
            current = common["chara_info"]["single_mode_chara_id"]
            require(type(current) is int, "育成标识异常")
            require(identity is None or identity == current, "混入了另一场育成")
            identity = current
        base = base_game(common, island)
        pending = event_info(common)
        phase = classify(kind, base, pending)
        status = pioneer(island)
        events_absent = common.get("unchecked_event_array") is None
        missing_home = base and base["playingState"] == 1 and not pending and not base["commands"]
        if missing_home or (base and kind not in ("race_end", "gain_skills", "finish") and events_absent):
            history.complete = False
            phase = "progress"
        if status and not set(PEOPLE).issubset(t for t, _ in status["characters"]):
            history.complete = False
            if phase in ("action", "plan"):
                phase = "progress"
        if (phase in ("action", "plan") and not status) or (phase == "action" and not has_action_panel(base)):
            phase = "progress"
            history.complete = False
        if base:
            if phase == "action":
                require(not common["home_info"].get("disable_command_info_array"), "未核对的动态禁用条件")
            base["training"] = visible_training(base, status) if phase == "action" else []
        result = common.get("command_result")
        frame = dict(
            version=1, seq=seq, endpoint=kind, phase=phase, displayOnly=True,
            day=base["turn"] + 1 if base else None, pending=pending, request=q,
            result=dict(command=result["command_id"], state=result["result_state"]) if result else None,
            baseGame=base, pioneer=status,
        )
        history.update(kind, q, common, frame)
        frame["history"] = history.snapshot()
        check_columns(frame)
        yield frame


def check_columns(frame):
    require(fits(frame, FRAME), "离线帧列或数值类型异常")
    require(frame["version"] == 1 and frame["displayOnly"], "离线帧标志无效")
    require(frame["endpoint"] in ENDPOINTS and frame["phase"] in PHASES, "离线帧来源或阶段无效")


def encode(frame):
    check_columns(frame)
    return json.dumps(frame, ensure_ascii=False, separators=(",", ":"))


def check_stream(records):
    from validate_dec17_frames import check_source, validate

    # 两个迭代器同步读取同一条记录，验证器不向转换器回传状态。
    def verified():
        source, reference = tee(records)
        for frame, original in zip(frames(source), reference, strict=True):
            decoded = json.loads(encode(frame))
            check_source(decoded, original)
            yield decoded

    return validate(verified())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--packets", type=Path, required=True)
    parser.add_argument("--check", action="store_true", help="仅在内存中核对帧及实录字段")
    args = parser.parse_args()
    source = packets(args.packets)
    try:
        if args.check:
            print(json.dumps(check_stream(source), ensure_ascii=False))
        else:
            count = 0
            for frame in frames(source):
                print(encode(frame))
                count += 1
            require(count, "未找到指定对局")
    except Exception as err:
        # 仅本地固定诊断允许透出。第三方解包、路径和协议错误可能带入原始参数。
        message = str(err) if isinstance(err, FrameError) else "无法读取指定对局或字段不完整"
        parser.exit(1, f"离线帧校验失败，{message}\n")


if __name__ == "__main__":
    main()
