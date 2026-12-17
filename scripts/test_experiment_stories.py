#!/usr/bin/env python3
"""不需要本机实录的实验候选回归。python -I -B -X utf8 scripts/test_experiment_stories.py"""

import json
import runpy
import sqlite3
import unittest
from contextlib import closing
from pathlib import Path
from types import SimpleNamespace

exporter = SimpleNamespace(**runpy.run_path(str(Path(__file__).with_name("export_experiment_stories.py"))))
catalog = json.loads(exporter.OUTPUT.read_bytes())
available = {row["story"]: row for row in catalog["stories"]}
missing = {row["story"]: row for row in catalog["missing"]}


def options(story):
    return available[story]["options"]


class CatalogTests(unittest.TestCase):
    def test_format_and_privacy(self):
        self.assertEqual(catalog.keys(), {"uma", "deck", "chain_limits", "stories", "missing"})
        self.assertEqual(len(available) + len(missing), len(catalog["stories"]) + len(catalog["missing"]))
        self.assertFalse(available.keys() & missing.keys())
        self.assertEqual(exporter.encode(catalog), exporter.OUTPUT.read_bytes())
        for story, entry in (missing | available).items():
            keys = {"story", "kind", "card", "day", "timing"}
            self.assertEqual(entry.keys(), keys | ({"options"} if story in available else set()))
            if entry["kind"] not in ("fixed", "new_year", "conditional"):
                self.assertIsNone(entry["day"])
            for group in entry.get("options", []):
                self.assertTrue(group)
                for result in group:
                    self.assertEqual(result.keys(), exporter.outcome().keys())

    def test_chain_holes_preserve_candidate_slots(self):
        self.assertEqual(catalog["chain_limits"], [3, 3, 3, 3, 3, 0])
        all_rows = (available | missing).values()
        for code, count in zip(catalog["deck"], catalog["chain_limits"], strict=True):
            card = code // 10
            actual = sorted(i["story"] for i in all_rows if i["card"] == card and i["kind"] == "chain")
            self.assertEqual(actual, [800000001 + 1000 * card + step for step in range(count)])
        self.assertTrue({830062001, 830062002, 830062003, 830260001} <= missing.keys())
        self.assertEqual(options(830019001)[0][0]["bond"], 5)
        self.assertTrue(options(830263003)[0][0]["missing_bond"])
        self.assertEqual(options(830263002)[1][0]["bond"], 5)

    def test_fixed_timing_and_uncertain_branches(self):
        fixed = {k: (v["day"], v["timing"]) for k, v in available.items() if v["kind"] == "fixed"}
        self.assertEqual(fixed, {501029113: (6, 1), 501029114: (17, 1), 501029115: (28, 1),
                                 501029104: (40, 1), 501029116: (44, 3), 501029117: (64, 1)})
        self.assertEqual(options(501029101)[0][0]["stats"], [0, 0, 0, 25, 0, 0])
        self.assertEqual(options(501029102)[1][0]["stats"], [8, 8, 8, 8, 8, 0])
        self.assertEqual(options(501029302), [[exporter.outcome(vital=20)]])
        self.assertEqual((available[501029302]["day"], available[501029302]["timing"]), (49, 6))
        self.assertEqual(missing[501029523]["kind"], "conditional")
        self.assertIsNone(missing[501029523]["day"])
        self.assertTrue({501029107, 501029108, 501029109, 501029118, 501029111} <= missing.keys())

    def test_lottery_is_only_the_observed_net_result(self):
        before = dict(turn=49, playing_state=5, vital=72, max_vital=112, motivation=5,
                      chara_effect_id_array=[26], skill_point=100)
        after = dict(before, turn=50, playing_state=1, vital=92)
        data = dict(chara_info=after, not_up_parameter_info={}, not_down_parameter_info={},
                    gain_partner_support_effect_array=[], event_effected_factor_array=[])
        self.assertEqual(exporter.observed_lottery(before, data), exporter.outcome(vital=20))
        for changes in (dict(turn=48), dict(motivation=4), dict(max_vital=110),
                        dict(chara_effect_id_array=[]), dict(vital=70)):
            with self.assertRaisesRegex(ValueError, "抽签前"):
                exporter.observed_lottery(dict(before, **changes), data)
        for changes in (dict(vital=112), dict(motivation=4), dict(chara_effect_id_array=[]), dict(skill_point=105)):
            with self.assertRaisesRegex(ValueError, "角色变化"):
                exporter.observed_lottery(before, dict(data, chara_info=dict(after, **changes)))
        for blocked in ("not_up_parameter_info", "not_down_parameter_info"):
            with self.assertRaisesRegex(ValueError, "截断"):
                exporter.observed_lottery(before, dict(data, **{blocked: {"status_type_array": [20]}}))

    def test_keep_unselected_and_unsupported_outcomes(self):
        self.assertEqual([i["add_flags"] for i in options(501029802)[1]], [[], [8]])
        self.assertEqual([i["unsupported"] for i in options(501029516)[1]], [False, True])
        self.assertEqual([i["unsupported"] for i in options(501029715)[0]], [True, True])
        self.assertEqual(options(501029715)[1][0]["vital"], 5)
        self.assertEqual(options(501029800)[0][0]["vital"], 25)
        self.assertEqual([i["hints"] for i in options(830230001)[1]], [[[20169, 1, 3]], [[20169, 1, 1]]])

    def test_bond_normalization_and_guest(self):
        self.assertEqual(exporter.unboosted(7, {"chara_effect_id_array": [8, 26]}), 5)
        self.assertEqual(exporter.unboosted(5, {"chara_effect_id_array": [26]}), 5)
        self.assertEqual([i[0]["bond"] for i in options(809049031)], [5, 5])
        for row in available.values():
            if row["kind"] == "guest":
                self.assertTrue(all(i["bond"] == 0 for part in row["options"] for i in part))

    def test_reject_unknown_display(self):
        effect = {"display_id": 99, "effect_value_0": 0, "effect_value_1": 0, "effect_value_2": 0}
        with self.assertRaisesRegex(ValueError, "未识别"):
            exporter.preview_outcome({"gain_param_array": [effect]}, available[501029101], {}, None)

    def test_reject_missing_option_and_wrong_event(self):
        event = {"event_id": 42, "event_contents_info": {"choice_array": [{}, {}]}}
        pending = ("exec_command", {}, {"unchecked_event_array": [event], "chara_info": {}})
        for event_id, reason in ((42, "索引"), (99, "请求")):
            preview = ("get_choice_reward", {"event_id": event_id}, {"choice_reward_array": [{"select_index": 1}]})
            with self.assertRaisesRegex(ValueError, reason):
                list(exporter.encounters([pending, preview], 102902, (1, 0, 2, 1)))

    def test_reject_unknown_story_and_wrong_support_owner(self):
        with closing(sqlite3.connect(":memory:")) as db:
            db.execute("CREATE TABLE single_mode_story_data "
                       "(story_id, card_id, card_chara_id, support_card_id, support_chara_id)")
            owners = {30257: 9049, 10058: 1072, 30230: 1058}
            for story, card in ((809049031, 30257), (801072002, 10058), (830230001, 30230)):
                with self.assertRaisesRegex(ValueError, "归属"):
                    exporter.verify_identity(db, owners, story, card)
                source = (0, owners[card]) if story < 820000000 else (card, 0)
                db.execute("INSERT INTO single_mode_story_data VALUES (?,0,0,?,?)", (story, *source))
                exporter.verify_identity(db, owners, story, card)
                with self.assertRaisesRegex(ValueError, "归属"):
                    exporter.verify_identity(db, owners, story, 10058 if card != 10058 else 30257)

    def test_refuse_guest_present_in_current_deck(self):
        exporter.verify_membership(available[801072002], exporter.CARDS)
        with self.assertRaisesRegex(ValueError, "身份冲突"):
            exporter.verify_membership(available[801072002], [10058])
        with self.assertRaisesRegex(ValueError, "身份冲突"):
            exporter.verify_membership(available[809049031], [10058])

    def test_capped_bond_needs_matching_owner_and_full_slot(self):
        before = {"evaluation_info_array": [{"target_id": i, "evaluation": 100} for i in (1, 2, 3, 4, 5, 6, 102, 103)]}
        blocked = {"evaluation_chara_id_array": [1091], "unsupported_evaluation_chara_id_array": [],
                   "unsupported_evaluation_support_card_id_array": []}

        def check():
            exporter.check_blocked(blocked, available[830263003], {30263: 1091}, exporter.CARDS, before)

        check()
        for value in ([1013], [1091, 1013]):
            blocked["evaluation_chara_id_array"] = value
            with self.assertRaisesRegex(ValueError, "封顶"):
                check()
        blocked["evaluation_chara_id_array"] = [1091]
        before["evaluation_info_array"][2]["evaluation"] = 96
        with self.assertRaisesRegex(ValueError, "封顶"):
            check()

    def test_merge_only_uncapped_positive_bond(self):
        capped = exporter.outcome(missing_bond=True, vital=10)
        known = exporter.outcome(bond=5, vital=10)
        self.assertEqual(exporter.merge_observed(capped, capped), capped)
        self.assertEqual(exporter.merge_observed(known, capped), known)
        self.assertEqual(exporter.merge_observed(capped, known), known)
        for earlier in (dict(known, bond=0), dict(known, vital=5), dict(known, missing_bond=True)):
            with self.assertRaisesRegex(ValueError, "基础牵绊"):
                exporter.merge_observed(earlier, capped)

    def test_reject_hidden_limit_staff_or_skill_changes(self):
        before = {k: 50 for k in exporter.ATTR}
        before.update({"max_" + k: 1000 for k in exporter.ATTR[:5]})
        before.update(motivation=3, vital=50, max_vital=100, fans=1, card_id=102902, chara_effect_id_array=[],
                      skill_array=[], skill_tips_array=[], support_card_array=[], training_level_info_array=[],
                      evaluation_info_array=[{"target_id": i, "evaluation": 20} for i in (1, 2, 3, 4, 5, 6, 102, 103)])

        def matches(after):
            return exporter.matches(options(501029101)[1][0], available[501029101], before, after, exporter.CARDS)

        actual = dict(before, vital=70)
        self.assertTrue(matches(actual))
        self.assertFalse(matches(dict(actual, max_speed=1001)))
        self.assertFalse(matches(dict(actual, skill_array=[1])))
        for target in (102, 103):
            changed = [dict(s, evaluation=21) if s["target_id"] == target else s for s in actual["evaluation_info_array"]]
            self.assertFalse(matches(dict(actual, evaluation_info_array=changed)))

    def test_reject_unverified_treatment_description(self):
        with closing(sqlite3.connect(":memory:")) as db:
            db.execute('CREATE TABLE text_data (category, "index", text)')
            db.execute("INSERT INTO text_data VALUES (394,16,'治療變胖 {0}')")
            db.execute("INSERT INTO text_data VALUES (394,19,'與剛才進行的訓練相應的參數 +{0}')")
            with self.assertRaisesRegex(ValueError, "文案"):
                exporter.verify_displays(db, "tw")

    def test_extra_training_keeps_distinct_treatment_branch(self):
        def row(option, effects):
            return {"select_index": option, "gain_param_array": [
                dict(display_id=key, effect_value_0=a, effect_value_1=b, effect_value_2=0) for key, a, b in effects
            ]}

        gain = [(2, 10, 5), (4, 9002, 5), (19, 5, 0)]
        rows = [row(1, gain), row(1, gain + [(16, 1, 0)]), row(2, [(1, 10, 5)])]
        exporter.verify_extra(rows)
        with self.assertRaisesRegex(ValueError, "加练"):
            exporter.verify_extra([rows[0], rows[0], rows[2]])
        with self.assertRaisesRegex(ValueError, "加练"):
            exporter.verify_extra([rows[1], rows[0], rows[2]])

    def test_report_byte_and_length_differences(self):
        for right in (b"abX", b"ab"):
            with self.assertRaisesRegex(ValueError, "字节 2 首差"):
                exporter.verify_file(b"abc", right)


if __name__ == "__main__":
    unittest.main()
