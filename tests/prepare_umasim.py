"""只解析本地固定版本的训练样例。原文与生成的数值均留在 target，不执行上游代码。"""

import json
import re
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / "target" / "references"
SUITE = CACHE / "mee1080-umasim/core/src/commonTest/kotlin/io/github/mee1080/umasim/scenario/mujinto"
TYPES = ["SPEED", "STAMINA", "POWER", "GUTS", "WISDOM", "FRIEND"]
# 对应 38c8759a5d4a24f9485d6c36d15eb5edbf7b66bc 的卡名和突破档。
DECKS = {
    9: [302424, 302154, 302064, 301614, 301474, 301354],
    10: [302424, 302574, 302064, 301614, 301474, 301354],
    11: [100774, 100894, 100914, 301214, 301404, 302474],
    12: [302424, 302154, 302064, 301614, 301474, 301354],
    13: [302314, 300334, 301434, 300744, 301974, 302044],
    14: [302484, 301794, 302014, 302274, 302554, 301554],
    15: [302424, 302154, 302064, 301614, 301474, 301354],
    16: [302424, 302064, 302154, 301434, 302314, 302044],
    17: [302264, 301734, 301874, 301534, 301794, 302484],
    18: [200724, 101234, 101204, 101154, 101064, 300821],
    19: [302264, 302014, 302564, 301874, 302424, 302574],
    20: [301511, 302484, 302154, 302564, 302424, 302574],
}
EVENT = re.compile(
    r"\.setFacility\(StatusType\.(\w+), (\d+)\)|\.setRelation\((\d+), (\d+)\)"
    r"|facilities - StatusType\.(\w+)|updatePhase\((\d)\)|speedSkillCount = (\d+)"
    r"|test(Island|Camp|)Training\(\s+baseCalcInfo,([\s\S]*?)base = Status\((.*?)\),"
    r"\s+scenario = Status\((.*?)\),"
)


def numbers(s):
    return [int(i) for i in s.split(",") if i.strip()]


def rows(number, deck, cards):
    source = (SUITE / f"MujintoCalculatorTest{number}.kt").read_text(encoding="utf-8")
    levels = [0] * 6
    bonds = [cards[str(cid // 10)]["cardValue"][cid % 10].get("initialJiBan", 0) for cid in deck]
    phase = speed_skills = 0
    if re.findall(r'" to (\d+),', source) != [str(c % 10) for c in deck]:
        raise ValueError(f"Test{number} 突破档不一致")
    for match in EVENT.finditer(source):
        facility, level, index, bond, removed, review, skills, mode, body, lower, upper = match.groups()
        if facility:
            levels[TYPES.index(facility)] = int(level)
        elif index:
            bonds[int(index)] = int(bond)
        elif removed:
            levels[TYPES.index(removed)] = 0
        elif review:
            phase = int(review)
        elif skills:
            speed_skills = int(skills)
        else:
            if mode == "Island":
                seats = [
                    (TYPES.index(slot), numbers(members), int(guests))
                    for slot, members, guests in re.findall(
                        r"Triple\(StatusType\.(\w+), listOf\(([\d, ]*)\), (\d+)\)", body
                    )
                ]
                command, ordinary_level = 3101, 0
            else:
                name, args = body.strip().split(",", 1)
                slot = TYPES.index(name.split(".")[1])
                args = numbers(args)
                ordinary_level = 0 if mode == "Camp" else args.pop(0)
                seats = [(slot, args[1:], args[0])]
                command = 3601 + slot if mode == "Camp" else [101, 105, 102, 103, 106][slot]
            if not seats or max(levels) > 3:
                raise ValueError(f"Test{number} 未识别的样例")
            yield dict(
                line=source.count("\n", 0, match.start()) + 1,
                command=command,
                level=ordinary_level,
                phase=phase,
                speed_skills=speed_skills,
                bonds=bonds.copy(),
                facilities=[(101 + i) * 100 + 10 * lv + (i < 5 and lv == 3) for i, lv in enumerate(levels)],
                seats=seats,
                lower=numbers(lower),
                upper=numbers(upper),
            )


def main():
    cards = json.loads((ROOT / "data/cardDB.json").read_text(encoding="utf-8"))
    output = [
        dict(suite=n, uma=104402 if n == 19 else 105202, deck=deck, cases=list(rows(n, deck, cards)))
        for n, deck in DECKS.items()
    ]
    if sum(len(s["cases"]) for s in output) != 272:
        raise ValueError("固定版本应有 272 组上下层预期")
    dest = CACHE / "umasim-training.json"
    dest.write_text(json.dumps(output, separators=(",", ":")) + "\n", encoding="utf-8")
    print(f"已解析 12 份样例文件，272 组上下层输入与预期保存在 {dest}")


if __name__ == "__main__":
    main()
