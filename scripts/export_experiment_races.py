#!/usr/bin/env python3
"""台服 102902 六卡的赛后与粉丝加成、条件胜利实验的全部候选。

python -I -B -X utf8 scripts/export_experiment_races.py --tw <台服主表> [--check]

只读取主表及仓内资产，不选择 URA 赛道、不读取实录名次或比赛结果。
"""

import argparse
import json
import runpy
import sqlite3
from contextlib import closing
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
DATA = SCRIPTS.parent / "data"
OUTPUT = DATA / "experiment_races.json"
UMA = 102902
DECK = [302604, 300624, 302634, 300194, 300440, 302574]
URA_DAYS = (74, 76, 78)


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def read_data(name):
    return json.loads((DATA / name).read_text(encoding="utf-8"))


def one(db, statement, key):
    rows = db.execute(statement, (key,)).fetchall()
    require(len(rows) == 1, f"主表 {key} 应恰有一行，实际 {len(rows)}")
    return rows[0]


def schedule(path):
    # 沿用目标导出器的组号展开及分支判定。JSON 的对象键是字符串。
    read_master = runpy.run_path(str(SCRIPTS / "export_race_goals.py"))["read_master"]
    cards, routes, finals = read_master(path)
    goals = read_data("race_goals.json")
    require(cards.get(UMA) == 1029 and goals["tw"].get(str(UMA)) == cards[UMA], "台服衣装与角色不符")
    route = routes[cards[UMA]]
    order = route["ura_order"]
    rounds = finals[order]
    archived = {"targets": rounds, "deadlines": {}, "ura_order": order}
    require(json.loads(json.dumps(route)) == goals["routes"][str(cards[UMA])], "普通目标与仓内数据不符")
    require(json.loads(json.dumps(archived)) == goals["finals"][str(order)], "URA 目标与仓内数据不符")
    require(not route["deadlines"] and len(route["targets"]) == 10, "普通目标新增分支或限期")
    require(rounds.keys() == set(URA_DAYS), "URA 轮数不符")
    pairs = []
    for day, races in sorted((route["targets"] | rounds).items()):
        require(len(races) == (41 if day in URA_DAYS else 1), f"T{day} 候选数不符")
        for program, rank, branch, flag, _ in races:
            require(branch == flag == 0 and (day not in URA_DAYS or rank == 1), f"T{day} 需要额外分支")
            pairs.append((day, program))
    require(len(pairs) == len({pid for _, pid in pairs}) == 133, "候选总数不符或编号重复")
    return sorted(pairs)


def level_value(values, level):
    # -1 代表本档没有新锚点。当前六卡所用的满级档都落在锚点或最后一个锚点之后。
    require(0 < level <= 50 and level % 5 == 0 and len(values) == 11, "卡片词条等级异常")
    require(all(isinstance(v, int) and v >= -1 for v in values), "词条值无效")
    end = level // 5
    if values[end] != -1:
        return values[end]
    earlier = [n for n in values[:end] if n >= 0]
    if not earlier:
        return 0
    require(all(n == -1 for n in values[end:]), "需要尚未核对的卡片等级插值")
    return earlier[-1]


def unique_bonus(db, unique, level):
    result = {15: 0, 16: 0}
    if not unique:
        return result
    row = one(db, """
        SELECT lv, type_0, value_0, value_0_1, value_0_2, value_0_3, value_0_4,
               type_1, value_1, value_1_1, value_1_2, value_1_3, value_1_4
        FROM support_card_unique_effect WHERE id=?
    """, unique)
    if level < row[0]:
        return result
    for offset in (1, 7):
        kind, value, a, b, c, d = row[offset:offset + 6]
        if kind in result:
            require(value >= 0 and not any((a, b, c, d)), f"未支持的复合固有 {unique}")
            result[kind] += value
        elif kind >= 100:
            # 本卡组的牵绊阈值属性和塔克擅长率均不影响比赛。遇到新增条件固有则停止。
            require((kind, value, a, b, c, d) in {
                (101, 80, 3, 2, 0, 0), (101, 80, 5, 2, 0, 0), (122, 19, 60, 0, 0, 0),
            }, f"未知条件固有 {unique}")
    return result


def card_bonus(db, code, card):
    card_id, rank = divmod(code, 10)
    owner, rarity, effect, unique = one(db, """
        SELECT chara_id, rarity, effect_table_id, unique_effect_id FROM support_card_data WHERE id=?
    """, card_id)
    require((card_id, owner, rarity) == (card["cardId"], card["charaId"], card["rarity"]), f"卡片不符 {card_id}")
    limits = one(db, "SELECT limit_0, limit_1, limit_2, limit_3, limit_4 FROM support_card_limit WHERE rarity=?", rarity)
    require(rank < len(limits), f"突破档越界 {code}")
    level = limits[rank]
    require(db.execute("SELECT 1 FROM support_card_level WHERE rarity=? AND level=?",
                       (rarity, level)).fetchall() == [(1,)], f"该突破档无等级 {code}")
    require(db.execute("SELECT 1 FROM support_card_effect_table WHERE id=? LIMIT 1", (effect,)).fetchone(),
            f"卡 {card_id} 没有效果表")
    rates = unique_bonus(db, unique, level)
    seen = set()
    for kind, *values in db.execute("""
        SELECT type, init, limit_lv5, limit_lv10, limit_lv15, limit_lv20, limit_lv25,
               limit_lv30, limit_lv35, limit_lv40, limit_lv45, limit_lv50
        FROM support_card_effect_table WHERE id=? AND type IN (15,16)
    """, (effect,)):
        require(kind not in seen, f"重复词条 {card_id}/{kind}")
        seen.add(kind)
        rates[kind] += level_value(values, level)
    require(seen == (set() if card_id == 30257 else {15, 16}), f"赛后或粉丝词条缺失 {card_id}")
    # cardDB 的 saiHou 已含解锁的常驻固有（例如 30019），这里只校验，不再相加。
    panel = card["cardValue"][rank]
    require(panel["filled"] and panel.get("saiHou", 0) == rates[15], f"{code} 的赛后加成与卡表不符")
    return dict(code=code, level=level, race=rates[15], fans=rates[16])


def verify_calendar(programs, calendar):
    # 两版主表的 133 个目标恰好相同。必须在筛选目标前核对整份台服赛历。
    fields = ("id", "grade", "need_fans", "field_size", "ground", "distance", "permission", "slot",
              "base_fans", "placed_fans")
    indexed = {}
    for region in ("shared", "tw"):
        for row in calendar[region]["programs"]:
            require(len(row) == len(fields), f"仓内赛历字段数不符 {row}")
            require(row[0] not in indexed, f"仓内台服赛历重复节目 {row[0]}")
            indexed[row[0]] = row
    for pid in sorted(indexed.keys() | programs.keys()):
        require(pid in programs, f"台服赛历首差，主表缺少节目 {pid}")
        require(pid in indexed, f"台服赛历首差，主表多出节目 {pid}")
        source = programs[pid]
        require(len(source) == len(fields), f"台服赛历首差，主表节目 {pid} 字段数不符")
        for field, actual, expected in zip(fields, source, indexed[pid], strict=True):
            require(actual == expected, f"台服赛历首差，节目 {pid} 的 {field} 主表 {actual}，仓内 {expected}")


def race_rows(db, pairs):
    read_programs = runpy.run_path(str(SCRIPTS / "export_race_calendar.py"))["programs"]
    programs = read_programs(db)
    verify_calendar(programs, read_data("race_calendar.json"))
    winners = {}
    for program, fans in db.execute("""
        SELECT p.id, f.fan_count FROM single_mode_program p
        JOIN single_mode_fan_count f ON f.fan_set_id = p.fan_set_id
        WHERE f."order"=1
    """):
        require(program not in winners, f"头名粉丝数重复 {program}")
        winners[program] = fans
    rows = []
    for day, program in pairs:
        require(program in programs, f"T{day} 赛事 {program} 不在台服赛历")
        fans = winners.get(program)
        require(isinstance(fans, int) and fans > 0, f"T{day} 赛事 {program} 缺少头名粉丝数")
        rows.append(dict(day=day, id=program, winner_fans=fans))
    return rows


def export(tw):
    stories = read_data("experiment_stories.json")
    require((stories["uma"], stories["deck"]) == (UMA, DECK), "P6 与 P7 的角色或编组不符")
    pairs = schedule(tw)
    data = read_data("cardDB.json")
    uri = tw.resolve(strict=True).as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        cards = [card_bonus(db, code, data[str(code // 10)]) for code in DECK]
        programs = race_rows(db, pairs)
    return dict(uma=UMA, cards=cards, programs=programs)


def encode(catalog):
    cards, programs = (",\n".join("    " + json.dumps(row) for row in catalog[key]) for key in ("cards", "programs"))
    return ("\n".join(["{", f'  "uma": {catalog["uma"]},', '  "cards": [', cards, "  ],",
                       '  "programs": [', programs, "  ]", "}"]) + "\n").encode("utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tw", type=Path, required=True, help="台服 master.mdb")
    parser.add_argument("--check", action="store_true", help="只读校验仓内实验赛事表")
    args = parser.parse_args()
    if OUTPUT.exists() and OUTPUT.samefile(args.tw):
        parser.error("输出文件不能覆盖主表")
    try:
        catalog = export(args.tw)
    except ValueError as err:
        parser.error(str(err))
    encoded = encode(catalog)
    if args.check:
        current = OUTPUT.read_bytes()
        if current != encoded:
            offset = next((i for i, (a, b) in enumerate(zip(current, encoded)) if a != b),
                          min(len(current), len(encoded)))
            parser.error(f"实验赛事表字节 {offset} 首差，仓内 {current[offset:offset+1]!r}，"
                         f"重新导出 {encoded[offset:offset+1]!r}")
    else:
        OUTPUT.write_bytes(encoded)
    race = sum(row["race"] for row in catalog["cards"])
    fans = sum(row["fans"] for row in catalog["cards"])
    print(f"台服 {UMA} · 赛后 {race}% · 粉丝 {fans}% · {len(catalog['programs'])} 场候选")


if __name__ == "__main__":
    main()
