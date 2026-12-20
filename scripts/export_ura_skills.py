"""从 URA 日文、繁中 skill_data.br 导出台服技能的唯一名称，需安装 Python brotli。"""

import argparse
import json
from pathlib import Path

import brotli


DATA = Path(__file__).resolve().parents[1] / "data"
OUTPUT = DATA / "ura_skills.json"


def export(jp: Path, tw: Path) -> bytes:
    groups = json.loads((DATA / "tw_pioneer.json").read_bytes())["skill_groups"]
    names = {}
    for source in (jp, tw):
        for skill in json.loads(brotli.decompress(source.read_bytes())):
            sid = skill["Id"]
            group = groups.get(str(sid))
            if group is not None and group != [skill["GroupId"], skill["Rarity"]]:
                raise ValueError(f"{source} 技能 {sid} 的技能组或稀有度与台服不符")
            # 先排除重名，再限定台服范围，避免把尚未实装的同名技能误认为已实装技能。
            name = skill["Name"].strip().replace("◯", "○").replace("〇", "○")
            if name:
                names.setdefault(name, set()).add(sid)
    aliases = {name: sid for name, ids in names.items() if len(ids) == 1 for sid in ids if str(sid) in groups}
    if not aliases:
        raise ValueError("未找到可映射的台服技能")
    return (json.dumps(aliases, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n").encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jp", required=True, type=Path, help="URA 日文 skill_data.br")
    parser.add_argument("--tw", required=True, type=Path, help="URA 繁中 skill_data.br")
    parser.add_argument("--check", action="store_true", help="只逐字节复核现有映射")
    args = parser.parse_args()
    if args.jp.samefile(args.tw):
        parser.error("请分别提供日文和繁中技能表")
    if OUTPUT.exists() and (OUTPUT.samefile(args.jp) or OUTPUT.samefile(args.tw)):
        parser.error("输出文件不能覆盖技能表")
    data = export(args.jp, args.tw)
    if args.check:
        if OUTPUT.read_bytes() != data:
            parser.error("ura_skills.json 与 URA 技能表导出结果不一致")
        print("ura_skills.json 逐字节一致")
    else:
        OUTPUT.write_bytes(data)


if __name__ == "__main__":
    main()
