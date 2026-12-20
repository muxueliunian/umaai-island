"""从台服主表导出小黑板的支援卡经验阈值、情热状态、技能分类与灵感分组、评价上限。"""

import argparse
import json
import sqlite3
from contextlib import closing
from pathlib import Path

OUTPUT = Path(__file__).resolve().parents[1] / "data" / "tw_pioneer.json"


def export(master: Path) -> bytes:
    uri = master.resolve(strict=True).as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        db.row_factory = sqlite3.Row
        levels = {}
        for rarity, *limits in db.execute(
            "SELECT rarity, limit_0, limit_1, limit_2, limit_3, limit_4 FROM support_card_limit ORDER BY rarity"
        ):
            rows = db.execute(
                "SELECT level, total_exp FROM support_card_level WHERE rarity=? ORDER BY level", (rarity,)
            )
            exp = []
            for level, threshold in rows:
                if level != len(exp) + 1 or (exp and exp[-1] >= threshold):
                    raise ValueError(f"稀有度 {rarity} 等级或经验阈值不连续")
                exp.append(threshold)
            if not exp or exp[0] != 0 or max(limits) > len(exp):
                raise ValueError(f"稀有度 {rarity} 的经验表不完整")
            levels[rarity] = dict(limits=limits, exp=exp)
        # 每技能每类只计一次。保留零掩码，区分无对应效果与主表缺项。
        skills = {}
        skill_groups = {}
        for row in db.execute("SELECT * FROM skill_data ORDER BY id"):
            effects = {row[k] for k in row.keys() if k.startswith("ability_type_")
                       and row[k.replace("ability_type_", "float_ability_value_")] > 0}
            groups = ({21, 22, 27}, {31}, {9})
            skills[row["id"]] = sum(1 << i for i, group in enumerate(groups) if group & effects)
            skill_groups[row["id"]] = [row["group_id"], row["rarity"]]
        groups = {}
        for card, effect, category in db.execute("""
            SELECT c.id, c.effect_id, e.effect_category FROM support_card_data c
            LEFT JOIN single_mode_chara_effect e ON c.effect_id=e.id
            WHERE c.support_card_type=3 ORDER BY c.id
        """):
            if category != 3 or effect in groups.values():
                raise ValueError(f"团体卡 {card} 的情热状态无效或重复")
            groups[card] = effect
        if set(levels) != {1, 2, 3} or not skills or not groups:
            raise ValueError("经验表、技能或团体卡数据缺失")
        # 评级名称仍查引擎常量。台服本版只发布了其中的前 98 档。
        thresholds = [r[0] for r in db.execute("SELECT min_value FROM single_mode_rank ORDER BY id")]
        constants = json.loads(OUTPUT.with_name("constants.json").read_text(encoding="utf-8"))
        if not thresholds or thresholds != constants["rank_scores"][:len(thresholds)]:
            raise ValueError("台服评价分档与引擎常量不一致")
    tables = dict(levels=levels, groups=groups, skills=skills, skill_groups=skill_groups, top_rank_score=thresholds[-1])
    return (json.dumps(tables, separators=(",", ":")) + "\n").encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tw", required=True, type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    if OUTPUT.exists() and OUTPUT.samefile(args.tw):
        parser.error("禁止覆盖主表")
    data = export(args.tw)
    if not args.check:
        OUTPUT.write_bytes(data)
    elif OUTPUT.read_bytes() != data:
        parser.error("tw_pioneer.json 与台服主表不一致")


if __name__ == "__main__":
    main()
