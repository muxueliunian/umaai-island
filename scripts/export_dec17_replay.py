#!/usr/bin/env python3
"""从台服 12/17 的单局响应及选项导出严格回放。用 --check 直接对照仓内字段。

此脚本只认识该局，其他场次需先核对剧情和结算来源。不输出请求头、帐号、时间戳或完整协议包。
"""
import argparse
import json
from pathlib import Path

import msgpack

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "tests" / "fixtures"
OUTPUT = FIXTURES / "continuous" / "dec17.json"
FIRST = "26-12-17 22-26-36-076"
LAST = "26-12-17 23-12-21-230"
CARDS = [302604, 300624, 302634, 300194, 300440, 302574]
ATTR = ("speed", "stamina", "power", "guts", "wiz")
PEOPLE = (1, 2, 3, 4, 5, 6, 102, 103)
REVIEW = (400011004, 400011008, 400011012, 400011017, 400011021)
CAMP = (3601, 3602, 3603, 3604, 3605)
TRAIN = (101, 105, 102, 103, 106)
STAFF = (400000009, 400000010, 400000011, 400000031)
# 以下剧情不直接改变人物快照。PJ 登场、升级、赠券等由核心推进，并对照行动前面板。
NOTICES = {
    400000400, 400000100, 400000005, 400000101, 400000102, 400000103,
    501029732, 501029733, 501029103, 501029105,
    400011000, 400011001, 400011029, 400011002, 400011003, 400011006, 400011007,
    400011010, 400011011, 400011014, 400011015, 400011016, 400011019, 400011020,
    400011024, 400011025, 400011026, 400011104, 400011109, 400011110,
}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def packet(path):
    try:
        return msgpack.unpackb(path.read_bytes(), strict_map_key=False)
    except msgpack.ExtraData as err:
        if any(err.extra):
            raise
        return err.unpacked


def stream(root):
    records = []
    choices = []
    for path in sorted(root.glob("26-12-17 2*single_mode_pioneer-*.msgpack")):
        if not FIRST <= path.name[:21] <= LAST:
            continue
        prefix, kind = path.stem.split("-single_mode_pioneer-")
        if prefix.endswith("Q"):
            if kind == "check_event":
                request = packet(path)["single_mode_check_event_request_common"]
                choices.append(tuple(request[k] for k in ("current_turn", "event_id", "choice_number")))
            continue
        if prefix.endswith("R") and kind not in ("finish", "gain_skills"):
            data = packet(path)["data"]
            if data.get("pioneer_data_set"):
                records.append((kind, data))
    require(len(records) == 332 and len(choices) == 201, "缺失响应或事件选择")
    return records, choices


def chara(d):
    return d["chara_info"]


def island(d):
    return d["pioneer_data_set"]


def points(d):
    return island(d)["pioneer_info"]["pioneer_pt"]


def hint_map(d):
    return {(h["group_id"], h["rarity"]): h["level"] for h in chara(d)["skill_tips_array"]}


def aptitudes(c):
    return {
        "ground": [c["proper_ground_" + key] for key in ("turf", "dirt")],
        "distance": [c["proper_distance_" + key] for key in ("short", "mile", "middle", "long")],
        "style": [c["proper_running_style_" + key] for key in ("nige", "senko", "sashi", "oikomi")],
    }


def snapshot(d):
    c = chara(d)
    ev = {r["target_id"]: r for r in c["evaluation_info_array"]}
    require(c["chara_effect_id_array"] in ([], [26]), "出现未知状态")
    skill, = c["skill_array"]
    return dict(
        stats=[c[key] for key in ATTR], limits=[c["max_" + key] for key in ATTR], pt=c["skill_point"],
        vital=c["vital"], max_vital=c["max_vital"], motivation=c["motivation"], fans=c["fans"],
        bonds=[ev[i]["evaluation"] for i in PEOPLE], aptitudes=aptitudes(c),
        hints=sorted([g, r, lv] for (g, r), lv in hint_map(d).items()),
        unique=[skill["skill_id"], skill["level"]], lucky=len(c["chara_effect_id_array"]),
        outing=[ev[6]["is_outing"], ev[6]["story_step"]],
    )


def difference(old, new):
    return [b - a for a, b in zip(old, new, strict=True)]


def effects(d, after):
    a, b = snapshot(d), snapshot(after)
    before, now = hint_map(d), hint_map(after)
    require(before.keys() <= now.keys(), "技能提示丢失")
    # 通用剧情只知道显示变化。高于 1200 的正增量取可复现显示值的偶数原值，并非已知原始奖励。
    stats = difference(a["stats"], b["stats"])
    for i, previous in enumerate(a["stats"]):
        stats[i] += max(0, stats[i] - max(0, 1200 - previous))
    return dict(
        stats=stats + [b["pt"] - a["pt"]],
        limits=[2 * v for v in difference(a["limits"], b["limits"])],
        vital=b["vital"] - a["vital"], max_vital=b["max_vital"] - a["max_vital"],
        motivation=b["motivation"] - a["motivation"],
        bonds=[[i, n] for i, n in enumerate(difference(a["bonds"], b["bonds"])) if n],
        hints=sorted([g, r, v - before.get((g, r), 0)] for (g, r), v in now.items() if before.get((g, r)) != v),
    )


def panel(d, slots):
    u = island(d)
    for row in u["evaluation_info_array"]:
        pid = row["target_id"]
        if row["is_pioneer_team"] and pid >= 1000 and pid not in slots:
            slots[pid] = len(slots)
    home = {r["command_id"]: r for r in d["home_info"]["command_info_array"]}
    enabled = sorted(cmd for cmd, row in home.items() if row["is_enable"])
    active = CAMP if 3601 in home else TRAIN
    shima = u["shima_training_info"] or {}
    inside = [slots[i] for row in shima.get("shima_training_partner_info_array", [])
              if row["facility_id"] == 106 for i in row["training_partner_id_array"]]
    outside = [[slots[i] for i in home.get(cmd, {}).get("training_partner_array", [])] for cmd in active]
    marked = sorted({slots[i] for r in home.values() for i in r["tips_event_partner_array"]})
    levels = {v["command_id"]: v["level"] for v in chara(d)["training_level_info_array"]}
    facilities = sorted(u["facility_info_array"], key=lambda v: v["facility_id"])
    plan = sorted(u["planning_info_array"], key=lambda v: v["priority"])
    return dict(
        placement=dict(outside=outside, house=inside, marked=marked), enabled=enabled,
        state=snapshot(d), points=points(d), tickets=shima.get("remain_num"),
        facilities=[v["state_id"] for v in facilities], plan=[v["target_state_id"] for v in plan],
        levels=[levels[cmd] for cmd in TRAIN], members=len(slots),
    )


def hint_draw(pools, d, after, slot, review=0):
    delta = effects(d, after)
    stats = delta["stats"]
    if review:
        base = (10, 15, 20, 25, 35)[review - 1]
        stats = difference([base] * 5 + [(60, 120, 150, 200, 300)[review - 1]], stats)
    hints = [row for row in delta["hints"] if not (review == 5 and row == [20051, 2, 1])]
    options = []
    before = hint_map(d)
    for i, code in enumerate(CARDS[:5]):
        if slot is not None and slot != i:
            continue
        card, rank = divmod(code, 10)
        pool = pools[str(card)]
        for n, item in pool["groups"].items():
            if "stats" in item:
                # 属性组只比显示值。越过 1200 的 +1 仍显示 +1，不能反推为必定 +2。
                shown = difference(snapshot(d)["stats"], snapshot(after)["stats"]) + [stats[5]]
                gain = item["stats"].copy()
                for axis, value in enumerate(snapshot(d)["stats"]):
                    over = max(0, gain[axis] - max(0, 1200 - value))
                    if over:
                        gain[axis] += max(1, over // 2) - over
                if review:
                    shown = stats
                match = not hints and gain == shown
            else:
                s = item["skill"]
                group, rarity = s["group"], s["rarity"]
                gain = min(5 - before.get((group, rarity), 0), s["levels"] + pool["bonus"][rank])
                match = not any(stats) and hints == [[group, rarity, gain]]
            if match:
                options.append(dict(slot=i, group=int(n)))
    require(len(options) == 1, f"T{chara(d)['turn']} 灵感来源不唯一 {options}")
    return options[0]


def source(event, d, after):
    story = event["story_id"]
    card = event["event_contents_info"]["support_card_id"]
    if card:
        slots = [i for i, code in enumerate(CARDS) if code // 10 == card]
        if not slots:
            return dict(kind="guest", card=card)
        if event["event_id"] == 10002:
            step = story % 1000
            return dict(kind="chain", card=card, slot=slots[0], series=story - step + 1, step=step)
        return dict(kind="support", card=card, slot=slots[0])
    if event["event_id"] in (3007, 3008, 3009):
        skill = chara(d)["skill_array"][0]
        return dict(kind="unique_level", skill=skill["skill_id"], before=skill["level"],
                    after=chara(after)["skill_array"][0]["level"])
    if story in STAFF:
        return dict(kind="staff")
    if story in (400000091, 501029111):
        return dict(kind="reporter" if story == 400000091 else "ending")
    require(story // 1000 == 501029, f"未知剧情 {story}")
    return dict(kind={7017: "extra_training", 10012: "mood_loss"}.get(event["event_id"], "uma"))


def new_turn(day):
    return dict(day=day, begin=dict(phase="begin", events=[]), end=dict(phase="end", events=[]),
                training_hints=[], begin_hint=None, end_hint=None)


def add_story(row, event, choice, d, after, pools, races):
    day = row["day"]
    story = event["story_id"]
    timing = event["play_timing"]
    info = event["event_contents_info"]
    count = len(info["choice_array"])
    begin, end = row["begin"], row["end"]
    delta = effects(d, after)
    if story in NOTICES:
        require(snapshot(d) == snapshot(after), f"T{day} 通知剧情 {story} 有额外奖励")
    elif story == 501029100:
        begin["fixed"] = dict(kind="debut")
    elif story in (501029101, 501029102):
        begin["fixed"] = dict(kind="new_year", choice=choice, effects=delta)
    elif story == 400000040:
        begin["fixed"] = dict(kind="inheritance", effects=delta, aptitudes=aptitudes(chara(after)))
    elif story == 501029718:
        end["outcome"] = dict(kind="rest", effects=delta)
    elif story in (400011107, 400011108):
        row["begin_hint" if timing == 1 else "end_hint"] = hint_draw(pools, d, after, None)
    elif story in (801000003, 400011106):
        partner = info["tips_training_partner_id"]
        draw = hint_draw(pools, d, after, partner - 1 if partner else None)
        row["training_hints"].append(draw)
    elif story in REVIEW:
        n = REVIEW.index(story) + 1
        assessment, = [r for r in island(after)["check_point_info_array"] if r["check_point_type"] == n]
        row["review"] = dict(
            period=n, grade=assessment["result_state"], hint=hint_draw(pools, d, after, None, n),
            result=snapshot(after), points=points(after),
        )
    elif story == 809049004:
        require(choice == 2, "本局塔克解锁应选第二项")
        row["unlock"] = True
        row["unlock_choice"] = choice
    elif story == 809049032:
        require(chara(d)["motivation"] == 5, "本局重复事件触发前应为满干劲")
        row["repeat"] = "capped"
    elif story == 400011111:
        row["gain_development"] = choice == 1
    elif story == 809049013:
        require(choice == 2, "本局塔克第三次外出应选第二项")
        row["third_choice"] = choice
    elif story in {809049001, 809049011, 809049012, 809049014, 809049015, 809049021, 809049022,
                   400011023, 400011027}:
        # 已由核心处理。T65 选本局第六槽的塔克。
        require(story != 400011023 or choice == 6, "T65 链接选择不符")
    elif 501029303 <= story <= 501029317 or 400000104 <= story <= 400000106:
        race = races[day]
        require(snapshot(d)["stats"] + [chara(d)["skill_point"]] == race["before"], "赛前值不符")
        require(snapshot(after)["stats"] + [chara(after)["skill_point"]] == race["after"], "赛奖不符")
        # 12 月实录赛奖的折半前数值沿用 P4 单笔对照。
        delta["stats"] = race["gain"]
        end["outcome"] = dict(kind="race", result=dict(
            program_id=race["program_id"], rank=race["rank"], fans=chara(after)["fans"],
            effects=delta, development=0, goal="met"))
    elif story == 400011105:
        end["outcome"]["result"]["development"] = points(after) - points(d)
    else:
        require(timing in (1, 2, 3, 6), f"未处理时点 {timing}")
        item = dict(story=story, source=source(event, d, after), effects=delta)
        if count > 1:
            item["choice"] = dict(selected=choice, total=count)
        (begin if timing == 1 else end)["events"].append(item)


def read_fixture(name):
    return json.loads((FIXTURES / name).read_text(encoding="utf8"))


def export(root):
    records, choices = stream(root)
    start = records[0][1]["single_mode_start_common"]
    opening = chara(start)
    cards = sorted(opening["support_card_array"], key=lambda r: r["position"])
    codes = [r["support_card_id"] * 10 + r["limit_break_count"] for r in cards]
    require(opening["card_id"] == 102902 and codes == CARDS, "不是本次台服对局")
    rows = {day: new_turn(day) for day in range(1, 79)}
    races = {r["day"]: r for r in read_fixture("race_results.json")["taiwan"]}
    pools = json.loads((ROOT / "data/hints.json").read_text(encoding="utf8"))["shared"]
    slots = {target: slot for slot, target in enumerate(PEOPLE)}
    decisions = iter(choices)
    boards = []
    plans = []
    for i, (kind, d) in enumerate(records):
        if not d.get("chara_info"):
            continue
        c = chara(d)
        day = c["turn"]
        row = rows[day]
        pending = d.get("unchecked_event_array") or []
        if kind == "check_point":
            row["after"] = snapshot(records[i - 1][1])
            row["points"] = points(records[i - 1][1])
        if kind == "planning":
            prev = records[i - 1][1]
            require(chara(prev)["playing_state"] == 35 and not prev["unchecked_event_array"], "规划时点错误")
            window = chara(prev)["turn"]
            plans.append(window)
            order = sorted(island(d)["planning_info_array"], key=lambda v: v["priority"])
            rows[window]["plan"] = [v["target_state_id"] for v in order]
        if kind == "race_end":
            race, = [r for r in d["race_history"] if r["turn"] == day]
            require((race["program_id"], race["result_rank"]) == (races[day]["program_id"], 1), "赛果不符")
        if not pending and c["playing_state"] == 1 and (d.get("home_info") or {}).get("command_info_array"):
            boards.append(day)
            row["panel"] = panel(d, slots)
            endpoint, action = records[i + 1]
            if endpoint == "race_entry":
                row["command"] = 401
            else:
                require(endpoint in ("exec_command", "shima_training_exec"), f"T{day} 行动缺失")
                result = action["command_result"]
                row["command"] = result["command_id"]
                require(result["result_state"] == 2, "本局应为成功行动")
                if row["command"] in TRAIN + CAMP + (3101,):
                    row["training"] = dict(success=True, result=snapshot(action), points=points(action))
        if pending:
            event, = pending
            turn, event_id, choice = next(decisions)
            endpoint, after = records[i + 1]
            require((turn, event_id, endpoint) == (day, event["event_id"], "check_event"), f"T{day} 事件错位")
            add_story(row, event, choice, d, after, pools, races)
        # 首个新回合响应还未处理所示剧情，保留上一日结算结果。评价日取 check_point 之前。
        if day > 1 and "after" not in rows[day - 1]:
            rows[day - 1].update(after=snapshot(d), points=points(d))
    require(next(decisions, None) is None and boards == list(rows), "回合或事件数量不符")
    require(plans == [3, 12, 24, 36, 48], "规划窗口不符")
    rows[78].update(after=snapshot(records[-1][1]), points=points(records[-1][1]))
    # 由先前独立提取的同训机会表补入未命中。未判定与判定未命中须分开。
    tucker, = [r for r in read_fixture("tucker.json") if r["date"] == "2026-12-17"]
    for day, _, outcome in tucker["unlock"]:
        require(rows[day].get("unlock", False) == bool(outcome), "解锁与独立样本不符")
        rows[day]["unlock"] = bool(outcome)
    for day, cmd, _, _, hit in tucker["repeat"]:
        require(rows[day]["command"] == cmd and ("repeat" in rows[day]) == bool(hit), "重复事件与独立样本不符")
        if not hit:
            rows[day]["repeat"] = "miss"
    require(len([t for t in rows.values() if "training" in t]) == 58, "训练记录数量不符")
    require(choices[0][:2] == (1, 3000) and snapshot(start) == snapshot(records[1][1]), "开局不符")
    return dict(uma=opening["card_id"], cards=codes, initial=snapshot(start), turns=list(rows.values()))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--packets", required=True, type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    result = export(args.packets)
    if args.check:
        expected = json.loads(OUTPUT.read_text(encoding="utf8"))
        for day, (actual, saved) in enumerate(zip(result["turns"], expected["turns"], strict=True), 1):
            keys = [key for key in actual.keys() | saved.keys() if actual.get(key) != saved.get(key)]
            require(actual == saved, f"T{day} 与实录不符 {keys}")
        require(expected == result, "开局信息不符")
    else:
        OUTPUT.parent.mkdir(parents=True, exist_ok=True)
        OUTPUT.write_text(format_trace(result), encoding="utf8", newline="\n")
    print("已核对 78 回合、201 笔事件处理及 5 个规划窗口")


def format_trace(trace):
    def compact(obj):
        return json.dumps(obj, ensure_ascii=False, separators=(",", ":"))

    head = [f'  "{k}": {compact(v)}' for k, v in trace.items() if k != "turns"]
    days = []
    for row in trace["turns"]:
        fields = [f'      "{k}": {compact(v)}' for k, v in row.items()]
        days.append("    {\n" + ",\n".join(fields) + "\n    }")
    return "{\n" + ",\n".join(head) + ',\n  "turns": [\n' + ",\n".join(days) + "\n  ]\n}\n"


if __name__ == "__main__":
    main()
