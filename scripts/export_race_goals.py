#!/usr/bin/env python3
"""从两服 master.mdb 只读导出无人岛目标赛与限期条件。

python -I -B -X utf8 scripts/export_race_goals.py --jp <日服主表> --tw <台服主表> [--check]

jp 和 tw 将各服完整衣装号映射到角色号。targets 按游戏回合保留每场候选的
program_id、最差达标名次、determine_race、determine_race_flag 和 sort_id。
URA 从各角色实际的预赛序号 ura_order 起算，同一序号的三轮目标逐字段相同时共用。
"""

import argparse
import json
import sqlite3
from contextlib import closing
from pathlib import Path

OUTPUT = Path(__file__).resolve().parents[1] / "data" / "race_goals.json"

# 仅取剧本 11 实际所属的普通和 URA 目标组。条件 1 引用比赛组，组号不一定是 program_id。
GOALS = """
SELECT r.chara_id, m.scenario_group_id, m.turn, m.condition_type,
       m.condition_id, m.condition_value_1, m.condition_value_2,
       m.determine_race, m.determine_race_flag, p.id, m.sort_id
FROM single_mode_route r
JOIN single_mode_route_race m USING (race_set_id)
JOIN single_mode_scenario_group s ON s.group_id = m.scenario_group_id
LEFT JOIN single_mode_race_group g ON m.condition_type = 1 AND g.race_group_id = m.condition_id
LEFT JOIN single_mode_program p ON p.id = g.race_program_id
WHERE r.scenario_id = 0 AND s.scenario_id = 11 AND m.scenario_group_id IN (100, 701)
ORDER BY r.chara_id, m.turn, m.sort_id, m.id, g.id
"""

CARDS = """
SELECT DISTINCT a.card_id, c.chara_id
FROM card_rarity_data a LEFT JOIN card_data c ON c.id = a.card_id
ORDER BY a.card_id
"""

URA = {74: 10001, 76: 10002, 78: 10003}


def read_master(path: Path) -> tuple[dict, dict, dict]:
    uri = path.resolve(strict=True).as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        cards = dict(db.execute(CARDS))
        routes = {}
        for chara, condition, priority in db.execute(
            "SELECT chara_id, condition_set_id, priority FROM single_mode_route WHERE scenario_id = 0"
        ):
            if chara in routes or condition or priority:
                raise ValueError(f"角色 {chara} 缺少唯一的无条件路线")
            routes[chara] = {"targets": {}, "deadlines": {}}
        if not cards or set(cards.values()) != routes.keys():
            raise ValueError(f"衣装与路线角色不符 {set(cards.values()) ^ routes.keys()}")

        finals = {chara: {} for chara in routes}
        for chara, group, day, kind, key, value, count, branch, flag, program, order in db.execute(GOALS):
            where = f"角色 {chara} T{day}"
            route = routes[chara]
            if group == 701:
                if (kind, key, value, count, branch, flag) != (1, URA.get(day), 1, 0, 0, 0):
                    raise ValueError(f"{where} URA 目标不符")
            elif not 1 <= day <= 72:
                raise ValueError(f"{where} 普通目标越界")

            if kind == 1:
                if not program or count != 0 or not 0 <= value <= 65535:
                    raise ValueError(f"{where} 比赛组 {key} 的赛事或名次无效")
                if order not in range(1, 256):
                    raise ValueError(f"{where} 目标序号 {order} 越界")
                table = finals[chara] if group == 701 else route["targets"]
                races = table.setdefault(day, [])
                if any(row[0] == program for row in races):
                    raise ValueError(f"{where} 重复赛事 {program}")
                # 顺序对应 Rust Target 的字段。保留所有候选，不用生成用的默认分支替代实选。
                races.append([program, value, branch, flag, order])
                continue

            if day in route["deadlines"]:
                raise ValueError(f"{where} 重复限期条件")
            if kind == 2 and key > 0 and value > 0 and count > 0 and not (branch or flag):
                goal = {"Races": {"grade": key, "max_rank": value, "count": count}}
            elif kind == 3 and value > 0 and not (key or count or branch or flag):
                goal = {"Fans": value}
            elif kind == 12:
                goal = "Special"
            else:
                raise ValueError(f"{where} 无法解释的条件 {kind} / {key} / {value} / {count}")
            route["deadlines"][day] = goal

    ura = {}
    for chara, route in routes.items():
        if 12 not in route["targets"]:
            raise ValueError(f"角色 {chara} 缺少出道赛")
        rounds = finals[chara]
        if rounds.keys() != URA.keys():
            raise ValueError(f"角色 {chara} 的 URA 目标缺失")
        order = rounds[74][0][4]
        route["ura_order"] = order
        if ura.setdefault(order, rounds) != rounds:
            raise ValueError(f"角色 {chara} 的 URA 目标与同序号路线不同")
    return cards, routes, ura


def export(jp: Path, tw: Path) -> bytes:
    jp_cards, routes, ura = read_master(jp)
    tw_cards, tw_routes, tw_ura = read_master(tw)
    for order, rounds in tw_ura.items():
        if ura.setdefault(order, rounds) != rounds:
            raise ValueError(f"两服序号 {order} 的 URA 赛事不同，不能共用")
    for chara, route in tw_routes.items():
        if routes.setdefault(chara, route) != route:
            raise ValueError(f"角色 {chara} 的两服路线不同，不能共用")

    # 每条路线独占一行，便于检查主表更新涉及哪些角色。
    finals = {order: {"targets": rounds, "deadlines": {}, "ura_order": order} for order, rounds in ura.items()}
    data = {"jp": jp_cards, "tw": tw_cards, "finals": finals, "routes": routes}
    lines = []
    for name, table in data.items():
        entries = [
            f'    "{key}": ' + json.dumps(value, separators=(",", ":"))
            for key, value in sorted(table.items())
        ]
        lines.append(f'  "{name}": {{\n' + ",\n".join(entries) + "\n  }")
    return ("{\n" + ",\n".join(lines) + "\n}\n").encode("utf-8")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jp", required=True, type=Path, help="日服 master.mdb")
    parser.add_argument("--tw", required=True, type=Path, help="台服 master.mdb")
    parser.add_argument("--output", default=OUTPUT, type=Path, help="目标赛 JSON 文件")
    parser.add_argument("--check", action="store_true", help="逐字节检查已导出文件，不写入")
    args = parser.parse_args()
    if args.jp.samefile(args.tw):
        parser.error("请分别提供日服和台服主表")
    if args.output.exists() and any(args.output.samefile(db) for db in (args.jp, args.tw)):
        parser.error("输出文件不能覆盖主表")
    data = export(args.jp, args.tw)
    if args.check:
        actual = args.output.read_bytes()
        if actual != data:
            end = min(len(actual), len(data))
            pos = next((i for i in range(end) if actual[i] != data[i]), end)
            parser.error(f"{args.output.name} 偏移 {pos}，文件 {actual[pos:pos+16]!r}，主表 {data[pos:pos+16]!r}")
        print(f"{args.output.name} 逐字节一致")
    else:
        args.output.write_bytes(data)


if __name__ == "__main__":
    main()
