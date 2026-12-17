"""离线帧边界测试，只用合成响应，不需要实机、账号或本地抓包。"""
import json
import sys
import unittest
from io import StringIO
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import export_dec17_frames as f


def sample(day=1, state=1, story=None, choices=0):
    """只构造帧所用字段，保留少量不应外泄的哨兵。"""
    c = dict(
        single_mode_chara_id=999991, card_id=102902, turn=day, scenario_id=11, playing_state=state,
        skill_point=12, vital=65, max_vital=100, motivation=3, fans=1, start_time="private",
        support_card_array=[dict(position=i, support_card_id=v // 10, limit_break_count=v % 10,
                                 exp=500, owner_viewer_id=999992) for i, v in enumerate(f.CARDS, 1)],
        evaluation_info_array=[dict(target_id=i, evaluation=30, is_appear=1, is_outing=0, story_step=0)
                               for i in f.PEOPLE],
        training_level_info_array=[dict(command_id=k, level=1) for k in f.TRAIN],
        skill_tips_array=[], skill_array=[], chara_effect_id_array=[],
    )
    for stat, value in zip(f.ATTR, (1199, 1200, 1201, 1288, 900), strict=True):
        c[stat], c["max_" + stat] = value, 1500
    for name in ("ground_turf", "ground_dirt", "distance_short", "distance_mile", "distance_middle",
                 "distance_long", "running_style_nige", "running_style_senko", "running_style_sashi",
                 "running_style_oikomi"):
        c["proper_" + name] = 1
    pioneer = dict(
        pioneer_info=dict(pioneer_pt=123, planning_cost=400, deck_id=3,
                          gain_shima_training_pt_array=[200, 400], target_race_gain_pioneer_point=60),
        evaluation_info_array=[dict(target_id=i, chara_id=9049 if i == 6 else 1000 + i,
                                    is_pioneer_team=int(i < 6)) for i in f.PEOPLE],
        facility_info_array=[dict(facility_id=i, state_id=i * 100) for i in range(101, 107)],
        training_exec_info_array=[dict(base_command_id=i, exec_count=0) for i in f.TRAIN],
        shima_training_info=dict(remain_num=1, shima_training_partner_info_array=[]),
        planning_info_array=[], check_point_info_array=[], command_info_array=[], pioneer_point_gain_info_array=[],
    )
    rows = [dict(command_id=i, is_enable=1, level=1, failure_rate=0, training_partner_array=[1, 6],
                 tips_event_partner_array=[1] if i == 3101 else [], params_inc_dec_info_array=[])
            for i in (3101, *reversed(f.TRAIN), 401)]
    content = dict(choice_array=[{} for _ in range(choices)], support_card_id=0, tips_training_partner_id=None)
    pending = [dict(story_id=story, event_id=12, play_timing=1, event_contents_info=content)] if story else []
    return dict(chara_info=c, pioneer_data_set=pioneer, unchecked_event_array=pending,
                home_info=dict(command_info_array=rows, race_entry_restriction=0, disable_command_id_array=[]))


def opening():
    start = sample(story=501029100)
    island = start.pop("pioneer_data_set")
    return [
        ("start", None, dict(single_mode_start_common=start, pioneer_data_set=island)),
        ("change_short_cut", dict(day=1), sample(story=501029100)),
        ("check_event", dict(day=1, event=12, choice=0), sample()),
    ]


def gain(value):
    return [dict(training_partner_id=1, effect_array=[dict(effect_type=19, effect_value=value)])]


def race_records():
    entry = sample(state=2)
    entry["chara_info"]["race_program_id"] = 1090
    start = dict(pioneer_data_set=entry["pioneer_data_set"], race_start_info=dict(program_id=1090))
    end = sample(state=4)
    end["chara_info"]["race_program_id"] = 1090
    end["race_history"] = [dict(turn=1, program_id=1090, result_rank=3, npc_count=8)]
    return opening() + [
        ("race_entry", dict(day=1, command=401, program=1090), entry),
        ("race_start", dict(day=1), start),
        ("race_end", dict(day=1), end),
    ]


class FrameTests(unittest.TestCase):
    def test_private_fields_and_raw_stats(self):
        frame = next(f.frames(opening()))
        line = f.encode(frame)
        for marker in ("999991", "999992", "private", "viewer", "owner", "start_time"):
            self.assertNotIn(marker, line)
        b = json.loads(line)["baseGame"]
        self.assertEqual(b["turn"], 0)
        self.assertEqual(b["stats"], [1199, 1200, 1202, 1376, 900])
        self.assertEqual(b["limits"], [1800] * 5)
        self.assertTrue(frame["displayOnly"])
        self.assertEqual(frame["phase"], "event")

    def test_no_lookahead_or_backfill(self):
        def records():
            yield from opening()
            raise AssertionError("读取了下一次响应")

        stream = f.frames(records())
        first, _, action = next(stream), next(stream), next(stream)
        self.assertIsNone(first["request"])
        self.assertNotIn("command", action["request"])
        self.assertEqual(action["baseGame"]["training"], [*f.TRAIN, 3101])
        self.assertEqual(action["baseGame"]["commands"][0]["hints"], [1])
        self.assertEqual(action["baseGame"]["commands"][1]["hints"], [])

    def test_missing_start_or_packet_disables_history(self):
        for data in (opening()[2:], opening()[0:1] + opening()[2:]):
            x = list(f.frames(data))[-1]
            self.assertFalse(x["history"]["complete"])
            self.assertTrue(all(v is None for k, v in x["history"].items() if k != "complete"))
            self.assertEqual(x["baseGame"]["pt"], 12)
            self.assertTrue(x["displayOnly"])

    def test_missing_sections_do_not_create_actions(self):
        for key in ("home_info", "unchecked_event_array", "pioneer_data_set"):
            row = sample()
            del row[key]
            x = next(f.frames([("check_event", None, row)]))
            self.assertEqual(x["phase"], "progress")
            self.assertEqual(x["baseGame"]["training"], [])

    def test_pending_beats_home_and_plan(self):
        for state in (1, 5, 35):
            row = sample(state=state, story=100, choices=2)
            x = next(f.frames([("check_event", None, row)]))
            self.assertEqual(x["phase"], "choice")
            self.assertEqual(x["pending"]["choices"], 2)
            self.assertEqual(x["baseGame"]["training"], [])
        self.assertEqual(f.classify("pioneer_live", dict(playingState=38, commands=[1]), None), "progress")

    def test_island_requires_ticket_and_an_ordinary_window(self):
        for enabled, tickets in (([401, 3101], 1), ([101, 3101], 0), ([101, 3101], None), ([3601, 3101], 1)):
            b = dict(enabled=enabled, disabled=[])
            self.assertNotIn(3101, f.visible_training(b, dict(tickets=tickets)))

    def test_tucker_meet_and_one_day_effects(self):
        first = sample(state=5, story=809049001)
        first.update(command_result=dict(command_id=3101, result_state=2),
                     gain_partner_support_effect_array=gain(60))
        tomorrow = sample(day=2)
        tomorrow["gain_partner_support_effect_array"] = gain(20)
        after = sample(day=3)
        after["command_result"] = dict(command_id=101, result_state=2)
        rows = opening() + [
            ("shima_training_exec", dict(day=1, command=3101), first),
            ("check_event", dict(day=1, event=12, choice=0), tomorrow),
            ("exec_command", dict(day=2, command=101), after),
        ]
        before, pending, active, expired = list(f.frames(rows))[-4:]
        self.assertEqual(before["history"]["islandSuccess"], 0)
        self.assertIsNone(pending["history"]["meetDay"])
        self.assertEqual(active["history"]["meetDay"], 1)
        self.assertEqual(active["history"]["meetCommand"], 3101)
        self.assertEqual([(r["day"], r["value"]) for r in active["history"]["specialty"]], [(2, 60), (2, 20)])
        self.assertEqual(expired["history"]["specialty"], [])
        self.assertEqual(expired["history"]["ordinarySuccess"], [1, 0, 0, 0, 0])

    def test_nonwinning_race_is_preserved(self):
        before, after = list(f.frames(race_records()))[-2:]
        self.assertIsNone(before["baseGame"])
        self.assertEqual(before["history"]["races"], [])
        self.assertEqual(after["history"]["races"], [dict(day=1, program=1090, rank=3)])

    def test_packet_pairing_uses_identifier_even_on_the_same_endpoint(self):
        root = Mock()
        keys = ("a" * 32, "b" * 32)

        def path(stamp, key, side):
            return Path(f"26-12-17 22-27-00-{stamp:03}-{key}{side}-single_mode_pioneer-check_event.msgpack")

        def data(p):
            if "Q-single_mode" in p.name:
                return dict(current_turn=1, event_id=12, choice_number=0)
            return dict(data={})

        with patch.object(f, "packet", side_effect=data):
            pairs = [path(i, keys[i // 2], "QR"[i % 2]) for i in range(4)]
            root.glob.return_value = pairs
            self.assertEqual(len(list(f.packets(root))), 2)
            root.glob.return_value = [pairs[0], pairs[3]]
            with self.assertRaisesRegex(ValueError, "不匹配"):
                list(f.packets(root))
            root.glob.return_value = pairs[:2] + [path(2, keys[0], "Q"), path(3, keys[0], "R")]
            with self.assertRaisesRegex(ValueError, "重复"):
                list(f.packets(root))
            root.glob.return_value = [pairs[1]]
            with self.assertRaisesRegex(ValueError, "缺少"):
                list(f.packets(root))

    def test_unknown_column_or_mapping_in_scalar_never_reaches_stdout(self):
        for field in ("nested", "header", "scalar", "request", "array"):
            x = list(f.frames(opening()))[-1]
            marker = {"private_key": 999999}
            if field == "nested":
                x["history"].update(marker)
            elif field == "header":
                x["endpoint"] = "private_key"
            elif field == "scalar":
                x["baseGame"]["raceRestriction"] = marker
            elif field == "request":
                x["request"].update(marker)
            else:
                x["baseGame"]["stats"][1] = marker
            with self.assertRaises(f.FrameError) as raised:
                f.encode(x)
            self.assertNotIn("private_key", str(raised.exception))
            self.assertNotIn("999999", str(raised.exception))
        rows = opening()
        rows[-1][-1]["home_info"]["race_entry_restriction"] = marker
        with self.assertRaises(f.FrameError):
            list(f.frames(rows))

    def test_cli_does_not_echo_bad_packet_values(self):
        with patch.object(f, "packets", return_value=iter([("private_key", None, {})])), \
                patch.object(sys, "argv", ["script", "--packets", "private_path"]), \
                patch.object(sys, "stdout", new_callable=StringIO) as out, \
                patch.object(sys, "stderr", new_callable=StringIO) as err:
            with self.assertRaises(SystemExit) as raised:
                f.main()
            self.assertEqual(raised.exception.code, 1)
            self.assertEqual(out.getvalue(), "")
            self.assertNotIn("private", err.getvalue())

    def test_null_events_or_missing_chara_are_incomplete(self):
        for key in ("unchecked_event_array", "chara_info", "home_info"):
            rows = opening()
            rows[-1][-1][key] = None
            x = list(f.frames(rows))[-1]
            self.assertEqual(x["phase"], "progress")
            self.assertFalse(x["history"]["complete"])
            self.assertIsNone(x["history"]["ordinarySuccess"])

    def test_sparse_roster_or_one_training_is_not_an_action_window(self):
        for key in ("crew", "missing", "disabled"):
            rows = opening()
            d = rows[-1][-1]
            crew = d["pioneer_data_set"]["evaluation_info_array"]
            home = d["home_info"]
            if key == "crew":
                crew[:] = [v for v in crew if v["target_id"] == 6]
            elif key == "missing":
                home["command_info_array"] = [r for r in home["command_info_array"] if r["command_id"] in (101, 401)]
            else:
                home["disable_command_id_array"] = list(f.TRAIN[1:])
            x = list(f.frames(rows))[-1]
            self.assertEqual(x["phase"], "progress")
            self.assertEqual(x["baseGame"]["training"], [])
            self.assertFalse(x["history"]["complete"])
        rows = opening()
        home = rows[-1][-1]["home_info"]
        home["command_info_array"] = [r for r in home["command_info_array"] if r["command_id"] == 401]
        x = list(f.frames(rows))[-1]
        self.assertEqual(x["phase"], "action")
        self.assertEqual(x["baseGame"]["training"], [])
        self.assertTrue(x["history"]["complete"])

    def test_single_or_empty_event_rejects_spurious_selection(self):
        for count in (0, 1):
            rows = opening()
            event = rows[1][-1]["unchecked_event_array"][0]
            event["event_contents_info"]["choice_array"] = [{} for _ in range(count)]
            rows[-1][1]["choice"] = 999
            with self.assertRaisesRegex(ValueError, "选项"):
                list(f.frames(rows))

    def test_t3_empty_choice_exception_is_limited_to_that_story(self):
        second = sample(day=2)
        second["command_result"] = dict(command_id=101, result_state=2)
        third = sample(day=3, story=400011001)
        third["command_result"] = dict(command_id=105, result_state=2)
        event = third["unchecked_event_array"][0]
        event["event_id"] = 211029
        rows = opening() + [
            ("exec_command", dict(day=1, command=101), second),
            ("exec_command", dict(day=2, command=105), third),
            ("check_event", dict(day=3, event=211029, choice=2), sample(day=3, state=35)),
        ]
        self.assertTrue(list(f.frames(rows))[-1]["history"]["complete"])
        event["story_id"] += 1
        with self.assertRaisesRegex(ValueError, "选项"):
            list(f.frames(rows))

    def test_rank_and_program_match_known_entry_and_actual_field(self):
        for patch_row in ({"program_id": 1234}, {"result_rank": 0}, {"result_rank": 10}, {"npc_count": None}):
            rows = race_records()
            race = rows[-1][-1]["race_history"][0]
            if "npc_count" in patch_row:
                del race["npc_count"]
            else:
                race.update(patch_row)
            with self.assertRaises(f.FrameError):
                list(f.frames(rows))
        rows = race_records()
        rows[-2][-1]["race_start_info"]["program_id"] = 1234
        with self.assertRaisesRegex(ValueError, "开赛场次"):
            list(f.frames(rows))
        rows = race_records()
        partial = list(f.frames(rows[-2:]))[-1]
        self.assertFalse(partial["history"]["complete"])
        self.assertIsNone(partial["history"]["races"])

    def test_request_fields_and_plan_order(self):
        rows = [dict(priority=2, target_state_id=10110, prev_state_id=0, facility_id=101),
                dict(priority=1, target_state_id=10610, prev_state_id=0, facility_id=106)]
        q = dict(current_turn=3, planning_info_array=rows, viewer_id=999991)
        self.assertEqual(f.request("planning", q), dict(day=3, plan=[10610, 10110]))
        rows[0]["priority"] = 1
        with self.assertRaisesRegex(ValueError, "优先级"):
            f.request("planning", q)
        cmd = dict(current_turn=32, command_id=0, command_group_id=390)
        self.assertEqual(f.request("exec_command", dict(single_mode_exec_command_request_common=cmd)),
                         dict(day=32, command=390))

    def test_mixed_session_and_bad_field_are_rejected(self):
        rows = opening()
        rows[-1][-1]["chara_info"]["single_mode_chara_id"] = 999993
        with self.assertRaisesRegex(ValueError, "另一场育成"):
            list(f.frames(rows))
        bad = sample()
        bad["home_info"]["command_info_array"][0]["training_partner_array"] = [{"secret": 12}]
        with self.assertRaisesRegex(ValueError, "非数值"):
            next(f.frames([("check_event", None, bad)]))


if __name__ == "__main__":
    unittest.main()
