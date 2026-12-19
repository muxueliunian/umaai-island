#!/usr/bin/env python3
"""从台服 master.mdb 导出无人岛目标行的协议编号，供在线局面校验。"""

import argparse
import json
import sqlite3
from contextlib import closing
from pathlib import Path

OUTPUT = Path(__file__).resolve().parents[1] / "data" / "tw_routes.json"

# 每个角色只导出一次。目标行保留协议中六个字段的顺序，不重复展开比赛组。
ROWS = """
SELECT r.chara_id, r.id, m.id, m.turn, m.race_type, m.condition_type, m.condition_id, m.condition_value_1
FROM single_mode_route r
JOIN single_mode_route_race m USING (race_set_id)
JOIN single_mode_scenario_group s ON s.group_id = m.scenario_group_id
WHERE r.scenario_id = 0 AND s.scenario_id = 11 AND m.scenario_group_id IN (100, 701)
ORDER BY r.chara_id, m.turn, m.id
"""


def export(master: Path) -> bytes:
    routes = {}
    uri = master.resolve(strict=True).as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        for chara, route, *goal in db.execute(ROWS):
            entry = routes.setdefault(chara, {"id": route, "goals": []})
            if entry["id"] != route or goal in entry["goals"]:
                raise ValueError(f"角色 {chara} 的目标或路线重复")
            entry["goals"].append(goal)
    known = json.loads(OUTPUT.with_name("race_goals.json").read_text(encoding="utf-8"))
    if set(known["tw"].values()) != routes.keys():
        raise ValueError("台服路线角色与 race_goals.json 不符")
    lines = [f'  "{chara}": ' + json.dumps(row, separators=(",", ":")) for chara, row in routes.items()]
    return ("{\n" + ",\n".join(lines) + "\n}\n").encode("utf-8")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tw", required=True, type=Path, help="台服 master.mdb")
    parser.add_argument("--check", action="store_true", help="仅逐字节核对现有表")
    args = parser.parse_args()
    if OUTPUT.exists() and OUTPUT.samefile(args.tw):
        parser.error("输出文件不能覆盖主表")
    data = export(args.tw)
    if args.check:
        if OUTPUT.read_bytes() != data:
            parser.error("tw_routes.json 与台服主表不符")
        print("tw_routes.json 逐字节一致")
    else:
        OUTPUT.write_bytes(data)


if __name__ == "__main__":
    main()
