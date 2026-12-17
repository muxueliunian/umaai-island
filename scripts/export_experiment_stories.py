#!/usr/bin/env python3
"""核对三局预览并导出台服 102902 固定六卡的实验候选，不导出对局时序或概率。

python -I -B -X utf8 scripts/export_experiment_stories.py --captures <11 月归档目录> --packets <12 月包目录> [--check]

候选只取下述主表范围。无选项实结是可重现实验样本，不能证明没有其他分支。
每组选项保留所有预览行，未支持结果与整段缺口均不可当作空奖励。
"""

import argparse
import json
import re
import sqlite3
import tomllib
from collections import Counter
from contextlib import closing
from pathlib import Path

import msgpack

ROOT = Path(__file__).resolve().parents[1]
DATA = ROOT / "data"
OUTPUT = DATA / "experiment_stories.json"
DECK = [302604, 300624, 302634, 300194, 300440, 302574]
CARDS = [code // 10 for code in DECK]
ATTR = ("speed", "stamina", "power", "guts", "wiz", "skill_point")
QUERIES = ("get_choice_reward", "check_event")
# 只在单笔效果未被截断，或唯一未知项为本卡牵绊时收录。
OBSERVED = {
    501029113, 501029114, 501029115, 501029116, 501029117, 501029500, 501029518,
    830019001, 830044001, 830260002, 830260003, 830263001, 830263003,
}
# 只取实际见过的来宾身份。30244 五维跨线且干劲封顶，10092 只有日服预览。
GUESTS = {801072002: 10058, 801098001: 10092, 830230001: 30230, 830244001: 30244}


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def packet(path):
    try:
        return msgpack.unpackb(path.read_bytes(), strict_map_key=False)
    except msgpack.ExtraData as err:
        if any(err.extra):
            raise
        return err.unpacked


def november(folder):
    with (folder / "manifest.toml").open("rb") as source:
        records = tomllib.load(source)["entry"]
    for entry in records:
        if not entry["key"].startswith("single_mode_pioneer/"):
            continue
        op = entry["key"].split("/")[1].split("#")[0]

        def read(side):
            name = entry[side + "_stem"]
            require(re.fullmatch(rf"(notify/[0-9]+-{side}|{side}_[0-9]+_[0-9]+)", name), "归档索引无效")
            return packet(folder / (name + ".msgpack"))

        yield op, read("request") if op in QUERIES else {}, read("response")["data"]


def december(folder):
    # 仅核对同一局。文件名的请求标识只用于内存配对。
    requests = {}
    for path in sorted(folder.glob("26-12-17 2*-single_mode_pioneer-*.msgpack")):
        if not "26-12-17 22-26-36-076" <= path.name[:21] <= "26-12-17 23-12-21-230":
            continue
        prefix, op = path.stem.split("-single_mode_pioneer-")
        pair = (op, prefix[22:-1])
        if prefix.endswith("Q"):
            if op in QUERIES:
                require(pair not in requests, "同一请求出现两次")
                requests[pair] = path
        elif prefix.endswith("R"):
            if op in QUERIES:
                require(pair in requests, "事件响应缺少请求")
            query = packet(requests.pop(pair)) if op in QUERIES else {}
            yield op, query, packet(path)["data"]
    require(not requests, "缺少事件响应")


def encounters(stream, expected, totals):
    pending = preview = None
    counts = Counter()
    for op, query, data in stream:
        data = data.get(f"single_mode_{op}_common", data)
        if op == "start":
            chara = data["chara_info"]
            deck = sorted(chara["support_card_array"], key=lambda row: row["position"])
            cards = [row["support_card_id"] for row in deck]
            if expected == 102902:
                require([i * 10 + row["limit_break_count"] for i, row in zip(cards, deck)] == DECK, "编组不符")
            require(chara["card_id"] == expected, "实录角色不符")
        if op in QUERIES:
            counts[op] += 1
            require(pending is not None, "缺少待处理剧情")
            event = pending["unchecked_event_array"][0]
            before = pending["chara_info"]
            request = query.get("single_mode_check_event_request_common", query)
            require(event["event_id"] == request["event_id"], "剧情和请求不匹配")
            if op == "get_choice_reward":
                require(preview is None, "重复的预览")
                preview = data["choice_reward_array"]
                n = len(event["event_contents_info"]["choice_array"])
                indices = {row["select_index"] for row in preview}
                require(indices == set(range(1, n + 1)), "选项索引不连续")
                counts["options"] += n
                counts["rows"] += len(preview)
                continue
            require(before["turn"] == request["current_turn"], "请求回合和剧情不符")
            if event["story_id"] == 501029302:
                old, new = pending["pioneer_data_set"], data["pioneer_data_set"]
                require(all(old[key] == new[key] for key in ("pioneer_info", "facility_info_array",
                                                             "planning_info_array", "evaluation_info_array"))
                        and old["shima_training_info"]["remain_num"] == new["shima_training_info"]["remain_num"],
                        "抽签前后另有剧本资源变化")
            yield event, before, data, cards, request["choice_number"], preview
            preview = pending = None
        if data.get("unchecked_event_array"):
            pending = data
    require(preview is None, "未结算预览")
    require(tuple(counts[k] for k in (*QUERIES, "options", "rows")) == totals, f"实录计数不符 {dict(counts)}")


def master(path):
    return sqlite3.connect(path.resolve(strict=True).as_uri() + "?mode=ro&immutable=1", uri=True)


def verify_displays(db, region):
    # 两服文案均将 16 指向随机治疗一个负面状态，19 指向刚训练的属性。没有给出治疗概率。
    expected = {
        "tw": {16: "隨機治療{0}個負面狀態", 19: "與剛才進行的訓練相應的參數"},
        "jp": {16: "ランダムな{0}個の悪いコンディションが治る", 19: "直前に行ったトレーニングに応じたパラメータ"},
    }[region]
    texts = dict(db.execute('SELECT "index", text FROM text_data WHERE category=394 AND "index" IN (16,19)'))
    require(all(label in texts.get(key, "") and "{0}" in texts[key] for key, label in expected.items()),
            f"{region} 加练效果文案不符")


def verify_identity(db, owners, story, card):
    rows = set(db.execute("""
        SELECT card_id, card_chara_id, support_card_id, support_chara_id
        FROM single_mode_story_data WHERE story_id=?
    """, (story,)))
    if card is not None:
        owner = owners[card]
        source = (story - 800000000) // 1000
        expected = (0, 0, 0, owner) if source < 10000 else (0, 0, card, 0)
        require(source == (owner if source < 10000 else card) and expected in rows, f"支援剧情归属不符 {story}")
    elif story == 400000091:
        require((0, 0, 0, 0) in rows, "记者剧情缺失")
    else:
        outfit = 102902 if 501029800 <= story <= 501029802 else 0
        require(story // 1000 == 501029 and (outfit, 1029, 0, 0) in rows, f"育成马剧情归属不符 {story}")


def candidates(db, owners):
    table = {}
    limits = []
    require(db.execute("SELECT chara_id FROM card_data WHERE id=102902").fetchall() == [(1029,)], "衣装不符")
    support = dict(db.execute("SELECT id, chara_id FROM support_card_data"))
    require(all(support.get(card) == chara for card, chara in owners.items()), "支援卡与角色不符")

    def add(story, kind, card=None, day=None, timing=1):
        require(story not in table, f"重复剧情 {story}")
        verify_identity(db, owners, story, card)
        table[story] = dict(story=story, kind=kind, card=card, day=day, timing=timing)

    for card in CARDS:
        rows = db.execute("""
            SELECT DISTINCT story_id, show_progress_1, show_progress_2
            FROM single_mode_story_data WHERE support_card_id=? AND story_id>=820000000
            ORDER BY story_id
        """, (card,)).fetchall()
        limits.append(len(rows))
        for i, (story, step, length) in enumerate(rows, 1):
            require((i, len(rows)) == (step, length) and story == 800000000 + 1000 * card + i,
                    f"连锁段数或编号不符 {card}")
            add(story, "chain", card)
        chara = owners[card]
        if card == 30257:
            require(chara == 9049, "塔克身份不符")
            add(809049031, "tucker", card)
            continue
        for (story,) in db.execute("""
            SELECT DISTINCT story_id FROM single_mode_story_data
            WHERE support_chara_id=? AND gallery_flag=2 AND story_id>=800000000
        """, (chara,)):
            add(story, "support", card)
    for story, card in GUESTS.items():
        require(card not in CARDS, f"来宾 {card} 已在目标编组内")
        add(story, "guest", card)

    # 只纳入本衣装、角色图鉴对应组及实录确认的普通剧情。缺奖励时仍保留身份。
    for story, group in db.execute("""
        SELECT DISTINCT story_id, gallery_list_id FROM single_mode_story_data
        WHERE card_chara_id=1029 AND ((card_id=102902 AND gallery_list_id BETWEEN 1 AND 3)
            OR (card_id=0 AND gallery_list_id BETWEEN 42001 AND 42009))
    """):
        add(story, "mood_loss" if 42004 <= group <= 42006 else "uma")
    add(501029516, "uma")
    add(501029524, "uma")
    add(501029715, "extra_training", timing=6)
    add(501029523, "conditional")
    # 角色固定剧情的时点来自图鉴分组并与请求核对。条件不明的不作必发处理。
    for number in (101, 102, 104, 107, 108, 109, 113, 114, 115, 116, 117, 300, 301, 302):
        story = 501029000 + number
        (group,) = db.execute("""
            SELECT DISTINCT gallery_list_id FROM single_mode_story_data
            WHERE story_id=? AND card_chara_id=1029 AND gallery_list_id>0
        """, (story,)).fetchone()
        kind = "conditional" if number in (107, 108, 109, 300, 301, 302) else "fixed"
        if number in (101, 102):
            kind = "new_year"
        add(story, kind, day=group // 1000, timing=6 if number >= 300 else 3 if number == 116 else 1)
    add(501029118, "conditional", day=72, timing=6)
    add(400000091, "conditional", day=78, timing=3)
    add(501029111, "conditional", day=78, timing=3)
    return table, limits


def outcome(**values):
    base = dict(stats=[0] * 6, vital=0, max_vital=0, motivation=0, bond=0, hints=[],
                add_flags=[], missing_bond=False, unsupported=False)
    return dict(base, **values)


def observed_lottery(before, data):
    """只记录台服抽签这一笔净效果。满干劲未变化不能推出其他状态下的奖励。"""
    after = data["chara_info"]
    require((before["turn"], before["playing_state"], before["vital"], before["max_vital"],
             before["motivation"], before["chara_effect_id_array"]) == (49, 5, 72, 112, 5, [26]),
            "抽签前实录条件改变")
    require(after == dict(before, turn=50, playing_state=1, vital=92), "抽签回复量不符或另有角色变化")
    require(not any(data["not_up_parameter_info"].values()) and not any(data["not_down_parameter_info"].values())
            and not data["gain_partner_support_effect_array"] and not data["event_effected_factor_array"],
            "抽签实结有截断或额外效果")
    return outcome(vital=after["vital"] - before["vital"])


def unboosted(bond, chara):
    return bond - (2 if 8 in chara["chara_effect_id_array"] else 0)


def verify_extra(preview):
    # 按原顺序保留两个选一结果。它们只差 16 的治疗，不可合并为必治或必不治。
    base = {(2, 10, 5, 0), (4, 9002, 5, 0), (19, 5, 0, 0)}
    expected = [(1, base), (1, base | {(16, 1, 0, 0)}), (2, {(1, 10, 5, 0)})]
    fields = ("display_id", "effect_value_0", "effect_value_1", "effect_value_2")
    require(len(preview) == len(expected), "加练结果行数不符")
    for row, (select, params) in zip(preview, expected, strict=True):
        actual = [tuple(gain[key] for key in fields) for gain in row["gain_param_array"]]
        require(row["select_index"] == select and sorted(actual) == sorted(params), "加练分支或实值不符")


def preview_outcome(row, entry, before, db):
    result = outcome()
    for item in row["gain_param_array"]:
        display = item["display_id"]
        key, amount, extra = (item[f"effect_value_{i}"] for i in range(3))
        require(extra == 0, "新增奖励参数")
        if display in (1, 2):
            change = amount if display == 1 else -amount
            if 1 <= key <= 5 or key == 30:
                result["stats"][5 if key == 30 else key - 1] += change
            else:
                result[{10: "vital", 11: "max_vital", 20: "motivation"}[key]] += change
        elif display in (4, 5) and entry["card"]:
            (chara,) = db.execute("SELECT chara_id FROM support_card_data WHERE id=?", (entry["card"],)).fetchone()
            require(key == chara and (display == 5) == (entry["kind"] == "guest"), "支援事件身份不符")
            # 来宾显示的牵绊并不记入编组内角色。
            if display == 4:
                result["bond"] = unboosted(amount, before)
                require(result["bond"] > 0, "牵绊基础值不可用")
        elif display == 6:
            group, rarity = db.execute("SELECT group_id, rarity FROM skill_data WHERE id=?", (key,)).fetchone()
            result["hints"].append([group, rarity, amount])
        elif display == 9 and key == 8:
            result["add_flags"].append(key)
        elif (entry["story"] == 501029715 and display in (4, 16, 19)) or (
            entry["story"] == 501029516 and (display, key, amount) == (40, 4, 26)
        ):
            # 理事长、当次训练属性和随机治疗需按行动与分支处理。变胖与幸运体质的交互也不推断。
            result["unsupported"] = True
        else:
            raise ValueError(f"剧情 {entry['story']} 未识别的奖励类别 {display}")
    return result


def hint_map(chara):
    return {(h["group_id"], h["rarity"]): h["level"] for h in chara["skill_tips_array"]}


def bonds(chara):
    rows = chara["evaluation_info_array"]
    values = {s["target_id"]: s["evaluation"] for s in rows}
    require(len(values) == len(rows) and {1, 2, 3, 4, 5, 6, 102, 103} <= values.keys(), "牵绊对象重复或缺失")
    return values


def delta(before, after):
    changes = {k: after[k] - before[k] for k in ("vital", "max_vital", "motivation")}
    hints = hint_map(before)
    new = hint_map(after)
    require(hints.keys() <= new.keys(), "灵感消失")
    changes["hints"] = sorted([g, r, lv - hints.get((g, r), 0)] for (g, r), lv in new.items()
                              if hints.get((g, r)) != lv)
    changes["stats"] = [after[k] - before[k] for k in ATTR]
    changes["limits"] = [after["max_" + k] - before["max_" + k] for k in ATTR[:5]]
    start = bonds(before)
    changes["bonds"] = [[i - 1, v - start[i]] for i, v in sorted(bonds(after).items()) if v != start[i]]
    return changes


def check_blocked(info, entry, owners, cards, before):
    blocked = info["evaluation_chara_id_array"]
    card = entry["card"]
    if blocked:
        require(card in cards and blocked == [owners[card]] and bonds(before)[cards.index(card) + 1] == 100,
                "牵绊封顶标记与本卡不符")
    guests = info["unsupported_evaluation_chara_id_array"]
    require(guests == ([owners[card]] if entry["kind"] == "guest" else []), "未编组牵绊对象不符")
    require(not info["unsupported_evaluation_support_card_id_array"], "存在额外的未编组卡牵绊")


def observed(entry, before, data, cards):
    """只接受允许名单中一次可辨认的结果，不给其他分支造数。"""
    after = data["chara_info"]
    changes = delta(before, after)
    blocked = {k for k, v in data["not_up_parameter_info"].items() if v}
    require(blocked <= {"evaluation_chara_id_array"}, "单笔奖励有封顶未决项")
    require(not any(data["not_down_parameter_info"].values()), "存在未核实的负面效果")
    require(not any(changes.pop("limits")) and before["chara_effect_id_array"] == after["chara_effect_id_array"],
            "额外上限或状态变化")
    for attr in ATTR[:5]:
        if before[attr] != after[attr]:
            require(after[attr] <= 1200 and after[attr] < after["max_" + attr], "属性变化不能反推")
    require(not changes["vital"] or 0 < after["vital"] < after["max_vital"], "体力可能截断")
    require(all(hint_map(after)[g, r] < 5 for g, r, _ in changes["hints"]), "灵感封顶")
    gains = changes.pop("bonds")
    if entry["card"]:
        slot = cards.index(entry["card"])
        missing = bonds(before)[slot + 1] == 100
        if not missing:
            require(len(gains) == 1 and gains[0][0] == slot and bonds(after)[slot + 1] < 100, "牵绊截断")
            changes["bond"] = unboosted(gains[0][1], before)
            require(changes["bond"] > 0, "无法反推基础牵绊")
        else:
            require(not gains, "满牵绊仍有额外变化")
            changes["missing_bond"] = True
    else:
        require(not gains, "角色剧情意外增加牵绊")
    return outcome(**changes)


def merge_observed(first, other):
    # 两份观察都封顶时仍然缺失。只有其他字段完全一致且实测基础值为正时才补牵绊。
    if first == other:
        return first
    known, capped = (other, first) if first["missing_bond"] else (first, other)
    require(not known["missing_bond"] and not known["unsupported"] and known["bond"] > 0
            and dict(known, missing_bond=True, bond=0) == capped, "单笔奖励或基础牵绊不一致")
    return known


def matches(result, entry, before, after, cards):
    if result["unsupported"]:
        return False
    constant = ["fans", "card_id", "support_card_array", "skill_array", "training_level_info_array"]
    constant.extend("max_" + attr for attr in ATTR[:5])
    constant.extend(key for key in before if key.startswith("proper_"))
    if any(before[key] != after[key] for key in constant):
        return False
    projected = {k: before[k] + change for k, change in zip(ATTR, result["stats"], strict=True)}
    projected["motivation"] = min(5, max(1, before["motivation"] + result["motivation"]))
    projected["max_vital"] = before["max_vital"] + result["max_vital"]
    projected["vital"] = max(0, min(projected["max_vital"], before["vital"] + result["vital"]))
    if any(after[k] != value for k, value in projected.items()):
        return False
    if set(after["chara_effect_id_array"]) != set(before["chara_effect_id_array"]) | set(result["add_flags"]):
        return False
    hints = hint_map(before)
    for group, rarity, levels in result["hints"]:
        hints[group, rarity] = min(5, hints.get((group, rarity), 0) + levels)
    expected = bonds(before)
    if result["bond"] or result["missing_bond"]:
        position = cards.index(entry["card"]) + 1
        if result["missing_bond"] and expected[position] != 100:
            return False
        bonus = 2 if 8 in before["chara_effect_id_array"] else 0
        expected[position] = min(100, expected[position] + result["bond"] + bonus)
    return expected == bonds(after) and hints == hint_map(after)


def verify_replay(replay, entry, before, after, selected):
    row = replay["turns"][before["turn"] - 1]
    phase = row["begin" if entry["timing"] == 1 else "end"]
    if entry["kind"] == "new_year":
        event = phase["fixed"]
        choice = event["choice"]
    else:
        event, = (e for e in phase["events"] if e["story"] == entry["story"])
        choice = event.get("choice", {}).get("selected", 0)
    require(choice == selected and event["effects"] == delta(before, after),
            f"P5 对照不符 {entry['story']}")


def verify_membership(entry, cards):
    if entry["card"] is not None:
        require((entry["card"] in cards) == (entry["kind"] != "guest"), f"当局来宾与编组身份冲突 {entry['story']}")


def extract(captures, packets, jp, tw):
    verify_displays(jp, "jp")
    verify_displays(tw, "tw")
    card_table = read_json(DATA / "cardDB.json")
    owners = {card: card_table[str(card)]["charaId"] for card in CARDS + list(GUESTS.values())}
    table, limits = candidates(tw, owners)
    require((table, limits) == candidates(jp, owners), "两服主表中候选范围有差异")
    metadata = read_json(DATA / "observed_stories.json")
    replay = read_json(ROOT / "tests/fixtures/continuous/dec17.json")
    require((replay["uma"], replay["cards"]) == (102902, DECK), "P5 角色或卡组不符")
    samples = (
        (november(captures / "steam-pioneer-20261116"), 109001, (7, 58, 14, 15)),
        (november(captures / "tw-20261116-mitm"), 100901, (15, 58, 33, 42)),
        (december(packets), 102902, (29, 201, 65, 73)),
    )
    previews = set()
    extra_previews = Counter()
    for stream, uma, totals in samples:
        for event, before, data, cards, choice, preview in encounters(stream, uma, totals):
            story = event["story_id"]
            if preview:
                previews.add(story)
            if story in (501009715, 501029715):
                require(preview and event["event_id"] == 7017, "加练缺少预览")
                verify_extra(preview)
                extra_previews[8 in before["chara_effect_id_array"]] += 1
            if story not in table:
                continue
            entry = table[story]
            verify_membership(entry, cards)
            check_blocked(data["not_up_parameter_info"], entry, owners, cards, before)
            info = event["event_contents_info"]
            require(metadata[str(story)] == dict(event=event["event_id"], timing=event["play_timing"],
                                                options=len(info["choice_array"])), f"剧情身份改变 {story}")
            require((entry["card"] or 0) == info["support_card_id"] and entry["timing"] == event["play_timing"]
                    and entry["day"] in (None, before["turn"]), f"剧情来源或时期不符 {story}")
            if story == 501029523:
                # 原始干劲奖励被上限遮蔽，不能由本次实结或其他模板补齐。
                require(data["not_up_parameter_info"]["status_type_array"] == [20], "角色剧情干劲封顶记录变化")
                continue
            if story == 501029302:
                require(uma == 102902 and preview is None and choice == 0, "抽签来源或选项不符")
                options = [[observed_lottery(before, data)]]
            elif preview and story != 801098001:
                options = [[] for _ in info["choice_array"]]
                for row in preview:
                    options[row["select_index"] - 1].append(preview_outcome(row, entry, before, tw))
            elif story in OBSERVED:
                require(not choice and len(info["choice_array"]) == 1, f"未知单笔选项 {story}")
                options = [[observed(entry, before, data, cards)]]
            else:
                continue
            if "options" in entry and story in OBSERVED:
                [[previous]], [[current]] = entry["options"], options
                options = [[merge_observed(previous, current)]]
            elif "options" in entry:
                require(entry["options"] == options, f"剧情候选不一致 {story}")
            entry["options"] = options
            require((choice == 0 and len(options) == 1) or 1 <= choice <= len(options), f"缺选择 {story}")
            after = data["chara_info"]
            require(any(matches(result, entry, before, after, cards) for result in options[(choice or 1) - 1]),
                    f"选中分支与实结不符 {story}")
            if uma == 102902:
                verify_replay(replay, entry, before, after, choice)
    require(len(previews) == 41, "三局预览剧情覆盖变化")
    require(extra_previews == {True: 2, False: 4}, "台服加练爱娇对照组发生变化")
    require(all("options" in table[i] for i in OBSERVED | {501029302}), "已知单笔效果缺失")
    ordered = [table[i] for i in sorted(table)]
    return dict(uma=102902, deck=DECK, chain_limits=limits,
                stories=[entry for entry in ordered if "options" in entry],
                missing=[entry for entry in ordered if "options" not in entry])


def export(captures, packets):
    with closing(master(captures / "master-20261123/master.mdb")) as jp, \
            closing(master(captures / "tw-20261121-mitm/master.mdb")) as tw:
        return extract(captures, packets, jp, tw)


def encode(catalog):
    lines = ["{"]
    for key in ("uma", "deck", "chain_limits"):
        lines.append(f'  "{key}": {json.dumps(catalog[key])},')
    for key in ("stories", "missing"):
        lines.append(f'  "{key}": [')
        lines.append(",\n".join("    " + json.dumps(row) for row in catalog[key]))
        lines.append("  ]," if key == "stories" else "  ]")
    return ("\n".join([*lines, "}"]) + "\n").encode("utf-8")


def verify_file(existing, exported):
    if existing != exported:
        first = next((i for i, (a, b) in enumerate(zip(existing, exported)) if a != b),
                     min(len(existing), len(exported)))
        raise ValueError(f"实验候选表字节 {first} 首差，仓内 {existing[first:first+1]!r}，"
                         f"重新导出 {exported[first:first+1]!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--captures", type=Path, required=True)
    parser.add_argument("--packets", type=Path, required=True)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    catalog = export(args.captures, args.packets)
    encoded = encode(catalog)
    if args.check:
        verify_file(OUTPUT.read_bytes(), encoded)
    else:
        OUTPUT.write_bytes(encoded)
    print(f"三局 51 次预览，41 个剧情，112 个选项，130 行结果。"
          f"台服目标卡组收录 {len(catalog['stories'])} 个剧情，{len(catalog['missing'])} 个缺口。")


if __name__ == "__main__":
    main()
