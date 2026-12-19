#!/usr/bin/env python3
"""从日台服只读主表导出 cardDB 范围内的支援卡词条。

python -I -B -X utf8 scripts/export_card_effects.py --jp <日服主表> --tw <台服主表> [--check]

cards 行为 [卡号,稀有度,[[类型,11个锚点的数组],...],[[常驻类型,值],...]]。
unlocks 行为 [卡号,固有解锁等级]，0 表示无固有。动态固有参数由 cardDB 提供。
两组各自按整行比较分服，等级不同不重复存储相同的词条。
"""

import argparse
import json
import runpy
import sqlite3
from contextlib import closing
from math import isclose
from pathlib import Path

DATA = Path(__file__).resolve().parents[1] / "data"
OUTPUT = DATA / "card_effects.json"
LEVELS = (1, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50)
FIELDS = {1: "youQing", 2: "ganJing", 8: "xunLian", 15: "saiHou",
          27: "failRateDrop", 28: "vitalCostDrop", 31: "wizVitalBonus"}
BONUS = (3, 4, 5, 6, 7, 30)
TYPES = FIELDS.keys() | set(BONUS) | {16}
SUPPLEMENT = {30282, 30293, 30300}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def interpolate(values, level):
    left, value = 0, 0
    for right, end in zip(LEVELS, values, strict=True):
        if end == -1:
            continue
        if right > level:
            if left == 0:
                return 0
            return value + (end - value) * (level - left) // (right - left)
        left, value = right, end
    return value


def regular_lines(db, table, card, *, supplement):
    cid = card["cardId"]
    result = {}
    for kind, *values in db.execute("""
        SELECT type, init, limit_lv5, limit_lv10, limit_lv15, limit_lv20, limit_lv25,
               limit_lv30, limit_lv35, limit_lv40, limit_lv45, limit_lv50
        FROM support_card_effect_table WHERE id=? ORDER BY type
    """, (table,)):
        if kind not in TYPES:
            continue
        require(kind not in result and all(type(v) is int and -1 <= v <= 100 for v in values)
                and max(values) > 0, f"卡 {cid} 重复或非法词条 {kind} {values}")
        result[kind] = values
    require(result, f"卡 {cid} 无普通词条")
    # 仅这三张日服卡的训练效果缺锚与 cardDB 满档冲突。在导出时补齐，所有突破档共用同一条曲线。
    if supplement and cid in SUPPLEMENT:
        values = result.get(8)
        require(values == [1] + [-1] * 8 + [10, 20], f"卡 {cid} 的训练效果锚点已改变 {values}")
        for rank, expected in enumerate((7, 8, 9)):
            level = 30 + rank * 5
            value = card["cardValue"][rank]["xunLian"]
            require(type(value) is int and value == expected and interpolate(values, level) == expected - 1,
                    f"卡 {cid} Lv{level} 的已知偏差已改变")
        values[6:9] = [row["xunLian"] for row in card["cardValue"][:3]]
    return result


def unique_lines(db, unique, card):
    cid = card["cardId"]
    require(bool(unique) == ("uniqueEffectType" in card), f"卡 {cid} 固有缺失或多出")
    if not unique:
        return 0, {}
    rows = db.execute("""
        SELECT lv, type_0, value_0, value_0_1, value_0_2, value_0_3, value_0_4,
                   type_1, value_1, value_1_1, value_1_2, value_1_3, value_1_4
        FROM support_card_unique_effect WHERE id=?
    """, (unique,)).fetchall()
    require(len(rows) == 1, f"卡 {cid} 固有缺失或重复")
    level, *slots = rows[0]
    require(type(level) is int and 1 <= level <= 35 + 5 * card["rarity"], f"卡 {cid} 固有等级越界 {level}")
    permanent = {}
    dynamic = []
    for line in (slots[:6], slots[6:]):
        kind, amount, *params = line
        if kind >= 100:
            # 引擎将 103 显式展开成训练词条，省略只影响擅长率的阈值行。
            if line == [101, 80, 19, 40, 0, 0]:
                continue
            if kind == 103:
                require(not any(params[1:]), f"卡 {cid} 的 103 固有参数无效")
                line = [103, amount, 8, params[0], 0, 0]
            dynamic.append(line)
        else:
            require(kind in TYPES | {0, 9, 10, 11, 12, 13, 14, 18, 19} and not any(params)
                    and type(amount) is int and 0 <= amount <= 100, f"卡 {cid} 未知常驻固有 {line}")
            if kind in TYPES:
                require(kind not in permanent and amount > 0, f"卡 {cid} 常驻词条重复或值无效 {line}")
                permanent[kind] = amount
    expected = [card["uniqueEffectParam"]] if card["uniqueEffectType"] else []
    if cid == 30137:
        # 对局层另补回这张卡未收进 cardDB 的第一组满牵绊效果。
        expected.insert(0, [101, 100, 1, 10, 2, 15])
    require(dynamic == expected, f"卡 {cid} 动态固有不符 {dynamic} 与 {expected}")
    return level, permanent


def panel(lines, permanent, level):
    result = {kind: interpolate(lines[kind], level) if kind in lines else 0 for kind in TYPES}
    for kind, value in permanent.items():
        if kind == 1:
            result[kind] = (100 + result[kind]) * (100 + value) / 100 - 100
        elif kind in (27, 28):
            result[kind] = 100 - (100 - result[kind]) * (100 - value) / 100
        else:
            result[kind] += value
    return result


def verify_full(card, limits, lines, unlock, permanent):
    # cardDB 已含日服常驻固有，无 type 16。先按这一口径核对，再统计台服锁定差异。
    cid = card["cardId"]
    locked = 0
    for level, row in zip(limits, card["cardValue"], strict=True):
        require(row["filled"], f"卡 {cid} 缺少 Lv{level} 卡面")
        expected = {kind: row.get(key, 0) for kind, key in FIELDS.items()}
        expected.update(zip(BONUS, row["bonus"], strict=True))
        actual = panel(lines, permanent, level)
        for kind, value in expected.items():
            require(isclose(value, actual[kind], rel_tol=0, abs_tol=1e-10),
                    f"卡 {cid} Lv{level} 词条 {kind} 主表 {actual[kind]}，卡表 {value}")
        if level < unlock and actual != panel(lines, {}, level):
            locked += 1
    return locked


def read_region(path, cards, *, japan):
    result, unlocks, locked = {}, {}, {}
    uri = path.resolve(strict=True).as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        listed = {cid for cid, in db.execute("SELECT id FROM support_card_data")} & cards.keys()
        require(listed, "本服与 cardDB 没有共有卡")
        limits = db.execute("""
            SELECT rarity, limit_0, limit_1, limit_2, limit_3, limit_4 FROM support_card_limit ORDER BY rarity
        """).fetchall()
        require(limits == [(r, *(15 + 5 * (r + rank) for rank in range(5))) for r in (1, 2, 3)],
                f"突破档上限与稀有度公式不符 {limits}")
        for cid, owner, rarity, table, unique in db.execute("""
            SELECT id, chara_id, rarity, effect_table_id, unique_effect_id FROM support_card_data ORDER BY id
        """):
            if cid not in cards:
                continue
            card = cards[cid]
            require(cid not in result and rarity in (1, 2, 3)
                    and (cid, owner, rarity) == (card["cardId"], card["charaId"], card["rarity"]),
                    f"卡 {cid} 重复或身份信息不符")
            lines = regular_lines(db, table, card, supplement=japan)
            unlock, permanent = unique_lines(db, unique, card)
            count = verify_full(card, limits[rarity - 1][1:], lines, unlock, permanent)
            if count:
                locked[cid] = count
            result[cid] = [cid, rarity, list(lines.items()), sorted(permanent.items())]
            unlocks[cid] = [cid, unlock]
        require(result.keys() == listed, f"本服卡片缺失 {sorted(listed - result.keys())}")
    print(f"卡 {len(result)}，按日服常驻口径验证 {len(result) * 5} 档，"
          f"本服固有锁定影响 {len(locked)} 张 {sum(locked.values())} 档")
    return {"cards": result, "unlocks": unlocks}


def main():
    parser = argparse.ArgumentParser(description="从日台服只读主表导出无人岛支援词条")
    parser.add_argument("--jp", type=Path, required=True)
    parser.add_argument("--tw", type=Path, required=True)
    parser.add_argument("--check", action="store_true", help="逐字节比较已导出的文件，不写盘")
    args = parser.parse_args()
    if args.jp.samefile(args.tw):
        parser.error("请分别提供日服和台服主表")
    cards = {int(k): v for k, v in json.loads((DATA / "cardDB.json").read_bytes()).items()}
    print("日服")
    jp = read_region(args.jp, cards, japan=True)
    require(jp["cards"].keys() == cards.keys() and SUPPLEMENT <= cards.keys(), "日服卡片范围不符")
    require(all(lv in (0, 1) for _, lv in jp["unlocks"].values()), "日服卡表常驻口径已改变")
    print("台服")
    tw = read_region(args.tw, cards, japan=False)
    encode = runpy.run_path(str(Path(__file__).with_name("export_race_calendar.py")))["encode"]
    content = encode(jp, tw)
    if args.check:
        actual = OUTPUT.read_bytes()
        if actual != content:
            pos = next((i for i, (a, b) in enumerate(zip(actual, content)) if a != b), min(len(actual), len(content)))
            parser.error(f"{OUTPUT.name} 偏移 {pos} 处不同，现有 {actual[pos:pos+32]!r}，导出 {content[pos:pos+32]!r}")
        print(f"{OUTPUT.name} 逐字节一致")
    else:
        OUTPUT.write_bytes(content)


if __name__ == "__main__":
    main()
