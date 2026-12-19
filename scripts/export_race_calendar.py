#!/usr/bin/env python3
"""生成无人岛赛历。只读两份 master.mdb，按本仓 umaDB.json 的衣装范围核对逐星适性。

python -I -B -X utf8 scripts/export_race_calendar.py --jp <日服主表> --tw <台服主表> [--check]

适性行依次为衣装编号、场地数组、距离数组。赛事行依次为 program_id、grade、
need_fan_count、entry_num、零基场地、零基距离、race_permission、年内半月序号、
头名基础粉丝、第 3/4/9 名基础粉丝数组。各名次直接取表值，兼容特殊赛制。
同一编号在两服的导出字段全部一致才存入 shared，其余各自独立。
"""

import argparse
import json
import sqlite3
from contextlib import closing
from itertools import groupby
from pathlib import Path

DATA = Path(__file__).resolve().parents[1] / "data"
OUTPUT = DATA / "race_calendar.json"

APTITUDES = """
    SELECT d.card_id, c.default_rarity, d.rarity,
           d.proper_ground_turf, d.proper_ground_dirt, d.proper_distance_short,
           d.proper_distance_mile, d.proper_distance_middle, d.proper_distance_long
    FROM card_rarity_data d
    LEFT JOIN card_data c ON c.id = d.card_id
    ORDER BY d.card_id, d.rarity
"""

PROGRAMS = """
    SELECT p.id, r.grade, p.need_fan_count, r.entry_num, c.ground,
           c.distance, p.race_permission, p.month, p.half,
           f1.fan_count, f3.fan_count, f4.fan_count, f9.fan_count
    FROM single_mode_program p
    LEFT JOIN race_instance i ON i.id = p.race_instance_id
    LEFT JOIN race r ON r.id = i.race_id
    LEFT JOIN race_course_set c ON c.id = r.course_set
    LEFT JOIN single_mode_fan_count f1 ON f1.fan_set_id = p.fan_set_id AND f1."order" = 1
    LEFT JOIN single_mode_fan_count f3 ON f3.fan_set_id = p.fan_set_id AND f3."order" = 3
    LEFT JOIN single_mode_fan_count f4 ON f4.fan_set_id = p.fan_set_id AND f4."order" = 4
    LEFT JOIN single_mode_fan_count f9 ON f9.fan_set_id = p.fan_set_id AND f9."order" = 9
    ORDER BY p.id
"""


def aptitudes(db: sqlite3.Connection, outfits: set[int]) -> dict:
    result = {}
    checked = 0
    for outfit, group in groupby(db.execute(APTITUDES), key=lambda row: row[0]):
        if outfit not in outfits:
            continue
        rows = list(group)
        first = rows[0][1]
        if first not in range(1, 6) or [row[2] for row in rows] != list(range(first, 6)):
            raise ValueError(f"衣装 {outfit} 星级缺失或重复")
        values = rows[0][3:]
        if not all(value in range(1, 9) for value in values):
            raise ValueError(f"衣装 {outfit} 适性越界 {values}")
        for row in rows:
            if row[3:] != values:
                raise ValueError(f"衣装 {outfit} 的 {row[2]} 星适性 {row[3:]} 与 {first} 星 {values} 不同")
        checked += len(rows)
        result[outfit] = [outfit, values[:2], values[2:]]
    listed = {row[0] for row in db.execute("SELECT id FROM card_data")} & outfits
    if listed != result.keys():
        raise ValueError(f"本服已收录的衣装缺少星级数据 {sorted(listed - result.keys())}")
    print(f"衣装 {len(result)}，逐星检查 {checked} 行，缺 {len(outfits - result.keys())} 套")
    return result


def programs(db: sqlite3.Connection) -> dict:
    result = {}
    for row in db.execute(PROGRAMS):
        pid, grade, fans, size, ground, meters, permission, month, half, base, third, fourth, ninth = row
        if None in row or pid <= 0 or pid in result or fans < 0 or size <= 0:
            raise ValueError(f"赛事记录缺失、重复或越界 {row}")
        if ground not in (1, 2) or meters <= 0 or month not in range(1, 13) or half not in (1, 2):
            raise ValueError(f"赛事场地、距离或日期无效 {row}")
        if not all(isinstance(v, int) for v in row[9:]) or not 0 < ninth <= fourth <= third <= base <= 0xFFFFFFFF:
            raise ValueError(f"赛事基础粉丝无效 {row}")
        # 5..9 包括 URA 等剧本专用比赛，仅按原始编号保留，不能列入自选赛。
        if permission not in range(1, 10) or grade not in (100, 200, 300, 400, 700, 800, 900, 1000):
            raise ValueError(f"未知赛事参赛条件或等级 {row}")
        distance = sum(meters > limit for limit in (1400, 1800, 2400))
        result[pid] = [pid, grade, fans, size, ground - 1, distance, permission, (month - 1) * 2 + half,
                       base, [third, fourth, ninth]]
    print(f"赛事 {len(result)} 场")
    return result


def read_region(path: Path, outfits: set[int]) -> dict:
    uri = path.resolve(strict=True).as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        region = {"aptitudes": aptitudes(db, outfits), "programs": programs(db)}
    if not all(region.values()):
        raise ValueError("适性或赛事为空")
    return region


def encode(jp: dict, tw: dict) -> bytes:
    regions = {"shared": {}, "jp": {}, "tw": {}}
    for field, left in jp.items():
        right = tw[field]
        shared = {key for key in left.keys() & right.keys() if left[key] == right[key]}
        for name, source, keys in (
            ("shared", left, shared),
            ("jp", left, left.keys() - shared),
            ("tw", right, right.keys() - shared),
        ):
            regions[name][field] = [source[key] for key in sorted(keys)]
    # 每行保留完整的一条记录，便于直接检查版本间的字段差异。
    blocks = []
    for name, fields in regions.items():
        arrays = []
        for key, rows in fields.items():
            lines = [json.dumps(row, separators=(",", ":")) for row in rows]
            arrays.append(f'"{key}":[\n' + ",\n".join(lines) + "\n]")
        blocks.append(f'"{name}":{{\n' + ",\n".join(arrays) + "\n}")
    return ("{\n" + ",\n".join(blocks) + "\n}\n").encode("utf-8")


def main() -> None:
    parser = argparse.ArgumentParser(description="从日台服只读主表导出无人岛赛历")
    parser.add_argument("--jp", type=Path, required=True)
    parser.add_argument("--tw", type=Path, required=True)
    parser.add_argument("--check", action="store_true", help="直接核对已导出的文件，不写盘")
    args = parser.parse_args()
    if args.jp.samefile(args.tw):
        parser.error("请分别提供日服和台服主表")
    outfits = {int(key) for key in json.loads((DATA / "umaDB.json").read_text(encoding="utf-8"))}
    print("日服")
    jp = read_region(args.jp, outfits)
    print("台服")
    tw = read_region(args.tw, outfits)
    content = encode(jp, tw)
    if args.check:
        actual = OUTPUT.read_bytes()
        if actual != content:
            limit = min(len(actual), len(content))
            pos = next((i for i in range(limit) if actual[i] != content[i]), limit)
            parser.error(f"{OUTPUT.name} 偏移 {pos} 处不同，现有 {actual[pos:pos+32]!r}，导出 {content[pos:pos+32]!r}")
        print(f"{OUTPUT.name} 逐字节一致")
    else:
        OUTPUT.write_bytes(content)


if __name__ == "__main__":
    main()
