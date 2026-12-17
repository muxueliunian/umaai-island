#!/usr/bin/env python3
"""离线检查台服实验赛程。python -I -B -X utf8 scripts/test_experiment_races.py"""

import json
import runpy
import sqlite3
import unittest
from collections import Counter
from contextlib import closing
from pathlib import Path
from types import SimpleNamespace

exporter = SimpleNamespace(**runpy.run_path(str(Path(__file__).with_name("export_experiment_races.py"))))
catalog = json.loads(exporter.OUTPUT.read_bytes())


class RaceExportTests(unittest.TestCase):
    def test_identity_and_card_bonus(self):
        self.assertEqual(catalog.keys(), {"uma", "cards", "programs"})
        self.assertEqual(catalog["uma"], 102902)
        self.assertEqual(exporter.encode(catalog), exporter.OUTPUT.read_bytes())
        stories = exporter.read_data("experiment_stories.json")
        panels = exporter.read_data("cardDB.json")
        cards = catalog["cards"]
        self.assertEqual([c["code"] for c in cards], stories["deck"])
        self.assertEqual([c["level"] for c in cards], [50, 50, 50, 50, 30, 50])
        self.assertEqual([c["race"] for c in cards], [5, 5, 10, 10, 1, 0])
        self.assertEqual([c["fans"] for c in cards], [15, 10, 15, 10, 5, 0])
        for row in cards:
            self.assertEqual(row.keys(), {"code", "level", "race", "fans"})
            card, rank = divmod(row["code"], 10)
            self.assertEqual(row["race"], panels[str(card)]["cardValue"][rank].get("saiHou", 0))

    def test_fixed_targets_and_all_finals(self):
        expected = [
            (12, 1090, 700), (23, 623, 6500), (31, 162, 10500), (34, 165, 11000), (38, 103, 3600),
            (44, 167, 10000), (54, 3, 13500), (57, 5, 10500), (69, 77, 10500), (70, 79, 30000),
        ]
        for day, start, fans in ((74, 2001, 7000), (76, 2101, 10000), (78, 2201, 30000)):
            expected.extend((day, i, fans) for i in range(start, start + 41))
        self.assertEqual(catalog["programs"], [dict(day=t, id=i, winner_fans=f) for t, i, f in expected])
        goals = exporter.read_data("race_goals.json")
        route = goals["routes"][str(goals["tw"]["102902"])]
        ura = goals["finals"][str(route["ura_order"])]
        targets = route["targets"] | ura["targets"]
        self.assertEqual(sorted((int(t), row[0]) for t, races in targets.items() for row in races),
                         [(t, i) for t, i, _ in expected])

    def test_grade_and_fan_scenarios_for_every_program(self):
        races = exporter.read_data("race_calendar.json")
        calendar = {p[0]: p for region in ("shared", "tw") for p in races[region]["programs"]}
        race = 100 + sum(c["race"] for c in catalog["cards"])
        fans = 100 + sum(c["fans"] for c in catalog["cards"])
        self.assertEqual((race, fans), (131, 155))
        credits = Counter()
        rewards = Counter()
        for row in catalog["programs"]:
            day = row["day"]
            _, grade, required, _, *_ = calendar[row["id"]]
            base = row["winner_fans"]
            if day in (74, 76, 78):
                count, gain, pt = 5, 10, {74: 40, 76: 60, 78: 80}[day]
                self.assertEqual((grade, required), (100, 0))
            else:
                count, gain, pt = {900: (3, 3, 30), 300: (4, 3, 35), 100: (5, 3, 45)}[grade]
            rewards[count, gain * race // 100, pt * race // 100] += 1
            # 只核对给定条件下的整数结算，不指定 URA 路线。
            credits[day, base * fans // 100, base * fans * 111 // 10000] += 1
        self.assertEqual(rewards, {(3, 3, 39): 1, (4, 3, 45): 1, (5, 3, 58): 8,
                                   (5, 13, 52): 41, (5, 13, 78): 41, (5, 13, 104): 41})
        self.assertEqual(len(credits), 13)
        self.assertEqual(credits[12, 1085, 1204], 1)
        self.assertEqual(credits[74, 10850, 12043], 41)
        self.assertEqual(credits[76, 15500, 17205], 41)
        self.assertEqual(credits[78, 46500, 51615], 41)

    def test_reject_japanese_calendar_despite_identical_experiment_candidates(self):
        calendar = exporter.read_data("race_calendar.json")
        programs = {row[0]: tuple(row) for key in ("shared", "jp") for row in calendar[key]["programs"]}
        self.assertTrue(all(row["id"] in programs for row in catalog["programs"]))
        with self.assertRaisesRegex(ValueError, "主表多出节目 1169"):
            exporter.verify_calendar(programs, calendar)

    def test_report_first_missing_or_changed_non_target(self):
        calendar = exporter.read_data("race_calendar.json")
        programs = {row[0]: tuple(row) for key in ("shared", "tw") for row in calendar[key]["programs"]}
        exporter.verify_calendar(programs, calendar)
        self.assertNotIn(1, [row["id"] for row in catalog["programs"]])
        first = programs.pop(1)
        with self.assertRaisesRegex(ValueError, "主表缺少节目 1"):
            exporter.verify_calendar(programs, calendar)
        programs[1] = (1, 200, *first[2:])
        programs.pop(2)
        with self.assertRaisesRegex(ValueError, "节目 1 的 grade 主表 200，仓内 100"):
            exporter.verify_calendar(programs, calendar)

    def test_reject_duplicate_shared_and_taiwan_key(self):
        calendar = exporter.read_data("race_calendar.json")
        calendar["tw"]["programs"].append(calendar["shared"]["programs"][0])
        with self.assertRaisesRegex(ValueError, "重复节目 1"):
            exporter.verify_calendar({}, calendar)

    def test_locked_unique_is_not_added(self):
        with closing(sqlite3.connect(":memory:")) as db:
            db.execute("""CREATE TABLE support_card_unique_effect (
                id, lv, type_0, value_0, value_0_1, value_0_2, value_0_3, value_0_4,
                type_1, value_1, value_1_1, value_1_2, value_1_3, value_1_4)""")
            db.execute("INSERT INTO support_card_unique_effect VALUES (30019,40,1,10,0,0,0,0,15,5,0,0,0,0)")
            self.assertEqual(exporter.unique_bonus(db, 30019, 39), {15: 0, 16: 0})
            self.assertEqual(exporter.unique_bonus(db, 30019, 40), {15: 5, 16: 0})
            db.execute("UPDATE support_card_unique_effect SET type_0=110")
            with self.assertRaisesRegex(ValueError, "条件固有"):
                exporter.unique_bonus(db, 30019, 50)

    def test_read_level_anchor_without_guessing_intermediate_values(self):
        rates = [-1, -1, -1, 1, -1, 1, 1, -1, -1, 5, -1]
        self.assertEqual(exporter.level_value(rates, 30), 1)
        self.assertEqual(exporter.level_value(rates, 50), 5)
        with self.assertRaisesRegex(ValueError, "插值"):
            exporter.level_value(rates, 35)


if __name__ == "__main__":
    unittest.main()
