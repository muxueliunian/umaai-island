#!/usr/bin/env python3
"""从台服 master.mdb 导出塔克事件回复量（25）与事件效果（26）的逐级锚点。"""

import argparse
import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from export_card_effects import DATA, interpolate, require

OUTPUT = DATA / "tw_friend.json"
FIELDS = {25: "eventRecoveryAmountUp", 26: "eventEffectUp"}
CURVES = """
SELECT c.id, c.rarity, e.type, e.init, e.limit_lv5, e.limit_lv10, e.limit_lv15,
       e.limit_lv20, e.limit_lv25, e.limit_lv30, e.limit_lv35, e.limit_lv40, e.limit_lv45, e.limit_lv50
FROM support_card_data c JOIN support_card_effect_table e ON e.id = c.effect_table_id
WHERE c.chara_id = 9049 AND c.support_card_type = 2 AND e.type IN (25, 26)
ORDER BY c.id, e.type
"""


def export(master: Path) -> bytes:
    cards = json.loads((DATA / "cardDB.json").read_bytes())
    curves = {}
    uri = master.resolve(strict=True).as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        for cid, rarity, kind, *anchors in db.execute(CURVES):
            card = cards[str(cid)]
            require(card["charaId"] == 9049 and rarity == card["rarity"], f"卡 {cid} 身份不符")
            require(all(type(v) is int and -1 <= v <= 100 for v in anchors), f"卡 {cid} 锚点越界")
            for rank, row in enumerate(card["cardValue"]):
                level = 15 + 5 * (rarity + rank)
                require(interpolate(anchors, level) == row[FIELDS[kind]], f"卡 {cid} Lv{level} 词条 {kind} 不符")
            curves.setdefault(cid, []).append([kind, anchors])
    require(curves.keys() == {10128, 30257}, "塔克卡片集合已变化")
    for cid, lines in curves.items():
        require([kind for kind, _ in lines] == [25, 26], f"卡 {cid} 事件词条缺失或重复")
    return (json.dumps(curves, separators=(",", ":")) + "\n").encode("utf-8")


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
            parser.error("tw_friend.json 与台服主表不符")
        print("tw_friend.json 逐字节一致")
    else:
        OUTPUT.write_bytes(data)


if __name__ == "__main__":
    main()
