"""用六局脱敏台服回包重放 island-bridge v1。仅从当前及更早的回包构造每次决策。

python -I -B scripts/replay_island_bridge.py --umaapi-root <umaapi> [--search-n 0]
加 --export logs/requests.jsonl 只导出输入。局号使用样本序号，decision_seq 使用回包序号。
记录不含开局蓝星和 special_home_id，传 null。T78 行动前停止，绝不回填终局信息。
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import sqlite3
import statistics
import subprocess
import sys
import time
from collections import Counter, defaultdict
from contextlib import closing
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PLAN_DAYS = [3, 12, 24, 36, 48]


def require(ok, message):
    if not ok:
        raise ValueError(message)


def load_exporter(root):
    # 使用宿主本身的卡级换算、面板口径、友情叠层和岛训券规则。不要调用读取终局蓝星的 capture()。
    path = root / "tools/agent_driver/export_island.py"
    spec = importlib.util.spec_from_file_location("export_island", path)
    api = importlib.util.module_from_spec(spec)
    sys.dont_write_bytecode = True
    spec.loader.exec_module(api)
    return api


def rows(path):
    with path.open(encoding="utf-8-sig") as f:
        for line in f:
            if line.strip():
                yield json.loads(line)


def line(value):
    return json.dumps(value, ensure_ascii=False, allow_nan=False, separators=(",", ":")) + "\n"


def fields(record, *names):
    return {name: record[name] for name in names}


def specialty():
    return dict(shared=[0] * 6, event=0)


class History:
    """只在日志侧累计已经发生的事实。每次产出的请求均拥有独立快照。"""

    def __init__(self, api, db, start):
        self.api, self.db = api, db
        cards = api.support_deck(db, start)
        self.slots = api.friendship_slots(db, cards)
        require(self.slots is not None, "样本含团体卡或无法解析的固有")
        self.cards = cards
        self.deck = dict(uma_id=start["board"]["chara"]["card_id"],
                         cards=[c["support_card_id"] * 10 + c["limit_break_count"] for c in cards],
                         card_levels=[c["level"] for c in cards], inherit_blue=None)
        self.tucker_slot = next((i for i, c in enumerate(cards) if c["support_card_id"] in (10128, 30257)), None)
        self.events = []
        self.active, self.next = specialty(), specialty()
        self.clicks = [0] * 5
        self.counts = [0] * 6
        self.tickets = self.previous = None
        self.spent = 0
        self.race_gains = {}
        self.race_start = None

    def observe(self, row):
        api, prev = self.api, self.previous
        kind = row["endpoint"].removeprefix("single_mode_pioneer/")
        turn, action = row["turn_after"], row["action"]
        chara = row["board"]["chara"]
        require(row["server"] == "tw" and row["scenario_id"] == 11 and row["version"] == 1
                and row["value_scale"] == "displayed" and chara["card_id"] == self.deck["uma_id"],
                "服别、版本、剧本或衣装与开局不符")
        if prev:
            require(prev["seq"] + 1 == row["seq"], "记录不连续")
            self.spent += max(0, prev["board"]["chara"]["skill_point"] - chara["skill_point"])
        if kind == "load":
            require(api.support_deck(self.db, row) == self.cards, "读档后卡组或等级发生变化")
        if kind == "exec_command" and action["command_type"] == 1:
            command = action["command_id"]
            if command in api.TRAIN and row["command_result"]["result_state"] == 2:
                self.clicks[api.TRAIN.index(command)] += 1
            if self.slots:
                context, _ = api.previews(self.db, prev, True)
                api.update_friend_counts(self.counts, self.slots,
                                         dict(action=command, context=context, turn=row["turn_before"]),
                                         row["command_result"])
        if kind == "race_entry":
            self.race_start = (row["turn_before"], action["program_id"], chara["fans"])
        if kind == "race_end":
            date, program, before = self.race_start
            self.race_gains[date, program] = chara["fans"] - before
            self.race_start = None
        if kind == "check_event":
            for event in prev["board"]["events"]:
                if event["event_id"] == action["event_id"] and event["story_id"] // 1000 == 809049:
                    self.events.append(dict(turn=row["turn_before"], event_id=event["event_id"],
                                            story_id=event["story_id"], choice=action["choice_number"] or None))
        if kind in api.ACTIONS:
            self.active = specialty()
        for partner in row["gain_partner_support_effect_array"] or []:
            for effect in partner["effect_array"]:
                if effect["effect_type"] == 19:
                    if kind == "check_event":
                        self.next["event"] = effect["effect_value"]
                    elif 1 <= partner["training_partner_id"] <= 6:
                        self.next["shared"][partner["training_partner_id"] - 1] = effect["effect_value"]
        if prev and turn > prev["turn_after"]:
            self.active = specialty() if api.is_camp(turn) else self.next
            self.next = specialty()
        self.tickets = api.ticket_count(prev, row, self.tickets)
        self.previous = row

    def tucker(self, turn, evaluations, goal):
        if self.tucker_slot is None:
            return None
        card = evaluations[self.tucker_slot + 1]
        met = any(e["story_id"] == 809049001 for e in self.events)
        stage = 3 if not card["is_appear"] and self.events else 2 if card["is_outing"] else int(met)
        blocked = self.api.is_camp(turn) or (goal and goal["condition_type"] == 1)
        return dict(card_slot=self.tucker_slot, stage=stage, outgoing_used=card["story_step"],
                    history_complete=True, events_seen=list(self.events),
                    active=specialty() if blocked else self.active,
                    next=dict(shared=self.next["shared"].copy(), event=self.next["event"]))

    def races(self):
        history = []
        for result in self.previous["race_history"] or []:
            rec = fields(result, "turn", "program_id", "result_rank")
            pair = (rec["turn"], rec["program_id"])
            if pair in self.race_gains:
                rec["fans_gained"] = self.race_gains[pair]
            history.append(rec)
        return history


def construction(row, tickets):
    data = row["scenario"]["data"]
    info = data["pioneer_info"]
    checks = [dict(period=c["check_point_type"], result_state=c["result_state"])
              for c in data["check_point_info_array"]]
    facilities = {f["facility_id"]: f["state_id"] for f in data["facility_info_array"]}
    active = [fields(p, "priority", "facility_id", "prev_state_id", "target_state_id")
              for p in sorted(data["planning_info_array"], key=lambda p: p["priority"])]
    points, thresholds = info["pioneer_pt"], info["gain_shima_training_pt_array"]
    turn = row["turn_after"]
    period = max((c["period"] for c in checks), default=0) + 1 if turn <= 60 else None
    settled = 0
    if period and active and not 37 <= turn <= 40:
        settled = max((n for n in thresholds if n <= points), default=0)
    return dict(period=period, facilities=[facilities[i] for i in range(101, 107)], pioneer_pt=points,
                planning_cost=info["planning_cost"], tickets=tickets, active_plan=active,
                check_points=checks, gain_shima_training_pt_array=thresholds, settled=settled)


def planning(db, progress):
    # 与宿主 master_db/pioneer.rs 和 scenario/pioneer.rs 相同，按主表 ID 排序。
    # 这里不用岛仓的升级图，以便独立发现两边数据差异。
    query = """SELECT facility_id, current_state_id, target_state_id, cost
               FROM single_mode_11_facility_lv_up WHERE cost <= ? ORDER BY id"""
    states = dict(enumerate(progress["facilities"], 101))
    edges = [dict(edge) for edge in db.execute(query, (progress["planning_cost"],))
             if states[edge["facility_id"]] == edge["current_state_id"]]
    return dict(period=progress["period"], planning_cost=progress["planning_cost"], legal_upgrades=edges)


def decision(history, epoch, search_n):
    api, db, row = history.api, history.db, history.previous
    turn, board = row["turn_after"], row["board"]
    chara, data = board["chara"], row["scenario"]["data"]
    plan = chara["playing_state"] == 35
    stage = "plan" if plan else "train"
    commands = board["commands"] if not plan or turn == 3 else []
    enabled = list(dict.fromkeys(c["command_id"] for c in commands if c["is_enable"]))
    disabled = list(dict.fromkeys(c["command_id"] for c in commands if not c["is_enable"]))
    races = [] if plan else [r["program_id"] for r in board["available_races"]]
    goal = None
    if not plan and board["goal"]:
        goal = fields(board["goal"], "route_race_id", "turn", "race_type", "condition_type",
                      "condition_id", "condition_value_1")
    if goal and goal["condition_type"] == 1:
        if 10001 <= goal["condition_id"] <= 10003:
            require(len(races) == 1, f"T{turn} URA 非唯一场次")
            goal["program_id"] = races[0]
        else:
            goal["program_id"] = goal["condition_id"]
    home = dict(enabled_commands=enabled, disabled_commands=disabled, special_home_id=None,
                route_id=chara["route_id"], goal_due=goal, available_races=races, race_history=history.races())

    levels = {e["command_id"]: e["level"] for e in row["training_level_info_array"]}
    ordinary = [levels[c] for c in api.TRAIN]
    camp = api.is_camp(turn)
    five = api.CAMP if camp else api.TRAIN
    by_id = {c["command_id"]: c for c in commands if c["command_type"] == 1}
    effective = [5] * 5 if camp else ordinary if plan else [max(1, by_id[c]["level"]) for c in five]
    context, panels = api.previews(db, row, True) if commands else (None, None)
    positions = dict(yayoi=None, reporter=None)
    if context:
        for slot, cid in enumerate(five):
            for key, target in (("yayoi", 102), ("reporter", 103)):
                if target in by_id[cid]["training_partner_array"]:
                    positions[key] = slot
    else:
        require(not plan or turn != 3, "T3 规划缺少站位")
    evaluation = {e["target_id"]: e for e in chara["evaluations"]}
    pj = sum(p["target_id"] > 6 and p["is_pioneer_team"] == 1 for p in data["evaluation_info_array"])
    state = dict(turn=turn, value_scale="displayed", five_status=[chara[s] for s in api.STATS],
                 five_status_limit=[chara["max_" + s] for s in api.STATS],
                 vital=chara["vital"], max_vital=chara["max_vital"], motivation=chara["motivation"],
                 skill_pt=chara["skill_point"], skill_pt_spent=history.spent, skill_score=0,
                 fans=chara["fans"], chara_effects=chara["chara_effect_id_array"],
                 training_levels=effective, ordinary_levels=ordinary, train_click_counts=history.clicks.copy(),
                 bonds=[evaluation[i]["evaluation"] for i in range(1, 7)],
                 noncard_bonds=dict(yayoi=evaluation[102]["evaluation"], reporter=evaluation[103]["evaluation"]),
                 noncard_positions=positions, pj_total=pj, hints=context["hints"] if context else [False] * 6,
                 seats=context["seats"] if context else [dict(cards=[], pj=0) for _ in range(6)],
                 friend_counts=history.counts.copy(), group_buff_active=None,
                 learned_skills=api.learned(db, chara["skill_array"]),
                 skill_tips=[fields(t, "group_id", "rarity", "level") for t in chara["skill_tips_array"]],
                 race_aptitudes=dict(ground=chara["proper_grounds"], distance=chara["proper_distances"],
                                     style=chara["proper_running_styles"]))
    progress = construction(row, history.tickets)
    request = dict(id=f"{epoch}-{turn}-{stage}", cmd="decide_" + stage,
                   correlation=dict(chara_epoch=epoch, turn=turn, stage=stage, decision_seq=row["seq"]),
                   deck=history.deck, state=state, construction=progress,
                   tucker=history.tucker(turn, evaluation, goal), home_constraints=home,
                   search=dict(seed=20261220, search_n=search_n, darc=False))
    if plan:
        request["planning"] = planning(db, progress)
    else:
        request["observed_panels"] = panels or []
        request["search"]["verify_panels"] = True
    return request


def export_requests(args, api):
    logs = args.umaapi_root / "umaclient/logs/agent"
    files = [logs / "pioneer-20261219-062202.enriched.turns.jsonl"]
    for batch, size in [("pioneer-probe-20261219-0819", 2), ("pioneer-probe-batch2-20261219-094325", 3)]:
        files.extend(logs / batch / "results" / f"run-{i}.turns.jsonl" for i in range(1, size + 1))
    master = args.master_db or args.umaapi_root / "captures/tw-20261121-mitm/master.mdb"
    requests = []
    with closing(sqlite3.connect(master.resolve().as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        db.row_factory = sqlite3.Row
        for epoch, path in enumerate(files, 1):
            history = None
            days = defaultdict(list)
            for row in rows(path):
                if history is None:
                    require(row["endpoint"] == "single_mode_pioneer/start", "缺少开局")
                    history = History(api, db, row)
                history.observe(row)
                board = row["board"]
                if board["chara"]["playing_state"] in (1, 35) and not board["events"]:
                    req = decision(history, epoch, args.search_n)
                    requests.append(req)
                    days[req["cmd"]].append(row["turn_after"])
                    if row["turn_after"] == 78 and req["cmd"] == "decide_train":
                        break
            require(days["decide_plan"] == PLAN_DAYS and days["decide_train"] == list(range(1, 79)),
                    f"第 {epoch} 局决策节点缺失或重复")
    return requests


def verify_excerpts(requests, api):
    """按行动前事实匹配节选。实际行动和赛果不参与匹配，也不用于构造请求。"""
    matched = []
    captures = ROOT / "crates/island-tools/tests/captures_2c"
    for path in sorted(captures.glob("*.json*")):
        for case in rows(path):
            for excerpt in case["turns"]:
                candidates = [q for q in requests if q["cmd"] == "decide_train"
                              and q["deck"]["uma_id"] == case["uma_id"] and q["deck"]["cards"] == case["cards"]
                              and q["state"]["turn"] == excerpt["turn"]
                              and q["observed_panels"] == (excerpt["panels"] or [])]
                require(len(candidates) == 1, f"{path.name} T{excerpt['turn']} 无法唯一匹配")
                req = candidates[0]
                state, progress = req["state"], req["construction"]
                before = {k: state[k] for k in ("vital", "max_vital", "motivation", "skill_pt", "fans")}
                for key in ("five_status", "five_status_limit"):
                    before[key] = list(map(api.raw_floor, state[key]))
                reviews = [[c["period"], c["result_state"]] for c in progress["check_points"]]
                before["construction"] = dict(period=progress["period"], facilities=progress["facilities"],
                                              points=progress["pioneer_pt"], tickets=progress["tickets"],
                                              last_result=max(reviews, default=None))
                require(before == excerpt["before"], f"{req['id']} 节选行动前状态不一致")
                if excerpt["context"] is not None:
                    context = {k: state[k] for k in ("training_levels", "seats", "hints", "bonds",
                                                     "friend_counts", "learned_skills")}
                    effects = state["chara_effects"]
                    context["trainer_bias"] = 0
                    for group in ({6: 2, 10: -2, 11: -5}, {12: 2, 13: -2}):
                        offsets = [group[x] for x in effects if x in group]
                        require(len(offsets) <= 1, f"{req['id']} 同组训练状态冲突")
                        context["trainer_bias"] += sum(offsets)
                    require(context == excerpt["context"], f"{req['id']} 节选训练条件不一致")
                matched.append(req)
    count = sum(len(q["observed_panels"]) for q in matched)
    require((len({q["id"] for q in matched}), count) == (11, 58), "节选缺失或重复")
    print(f"captures_2c 已匹配 {len(matched)} 个行动日、{count} 项面板，计入原局。")


def verify_plan(req, answer):
    diag = answer["diagnostics"]
    require(0 < diag["coarse_kept"] <= diag["raw_candidates"], "规划候选计数不符")
    require((diag["chosen_mean_score"] is not None) == (answer["decision_source"] == "search"),
            "规划均分与决策来源不符")
    costs = defaultdict(dict)
    for edge in req["planning"]["legal_upgrades"]:
        costs[edge["facility_id"]][edge["target_state_id"]] = edge["cost"]
    balance = req["planning"]["planning_cost"]
    require(answer["targets"], "空计划")
    for index, target in enumerate(answer["targets"], 1):
        edges = costs.pop(target["facility_id"], {})
        require(target["priority"] == index and target["target_state_id"] in edges, "无效优先级、重复设施或非法升级")
        balance -= edges[target["target_state_id"]]
    require(balance >= 0 and all(max(edges.values()) > balance for edges in costs.values()), "预算超支或必须续选")


def verify_train(req, answer):
    home, diag = req["home_constraints"], answer["diagnostics"]
    panels = req["observed_panels"]
    require(answer["panel_verify"] == dict(checked=len(panels), mismatches=[]), "双检结果与面板数不符")
    candidates = diag["candidates"]
    require(len(candidates) == diag["candidate_count"] and 0 <= diag["chosen_index"] < len(candidates)
            and candidates[diag["chosen_index"]]["action"] == answer["action"], "候选与建议不一致")
    require((answer["decision_source"] == "forced_single") == (len(candidates) == 1), "单候选来源不符")
    turn = req["state"]["turn"]
    training_ids = (3601, 3602, 3603, 3604, 3605) if 37 <= turn <= 40 or 61 <= turn <= 64 or turn >= 73 else (
        101, 105, 102, 103, 106)
    other = dict(island_train=3101, rest=701, outing=301, camp_outing=3606, tucker_outing=390, clinic=801, race=401)
    ids = {p["command_id"] for p in panels}
    goal = (home["goal_due"] or {}).get("program_id")
    for candidate in candidates:
        if answer["decision_source"] == "search":
            require(0 < candidate["samples"] <= req["search"]["search_n"] and candidate["mean_score"] is not None,
                    "精搜候选样本数或均分无效")
        else:
            require(candidate["samples"] == 0 and candidate["mean_score"] is None, "未搜索却返回了采样统计")
        action = candidate["action"]
        cid = action["command_id"]
        if action["kind"] == "train":
            require(0 <= action["slot"] < 5 and cid == training_ids[action["slot"]], "训练槽位与指令不符")
        else:
            require(cid == other.get(action["kind"]), "行动种类与指令不符")
        require(cid in home["enabled_commands"] and cid not in home["disabled_commands"], "返回了不可用指令")
        if action["kind"] in ("train", "island_train"):
            require(cid in ids, "训练候选没有观测面板")
        if action["kind"] == "race":
            require(cid == 401 and action["program_id"] in home["available_races"], "无效的比赛节目")
            expected = "final" if turn in (74, 76, 78) else "target" if goal is not None else "optional"
            require(action["race_kind"] == expected, "赛事类别错误")
        if goal is not None:
            require(action["kind"] == "race" and action["program_id"] == goal, "错过了当日目标赛")


def exchange(process, request):
    start = time.perf_counter()
    process.stdin.write(line(request))
    process.stdin.flush()
    reply = process.stdout.readline()
    elapsed = (time.perf_counter() - start) * 1000
    require(reply, f"{request['id']} 未收到响应")
    answer = json.loads(reply)
    require(answer["id"] == request["id"] and answer["ok"] is True, f"{request['id']} {answer.get('error')}")
    if "correlation" in request:
        require(answer["correlation"] == request["correlation"], "响应节点不匹配")
        answer["diagnostics"].pop("elapsed_ms", None)
    return answer, elapsed


def replay(bridge, packets):
    durations, sources = defaultdict(list), Counter()
    decisions = []
    repeat = {}
    with subprocess.Popen([str(bridge.resolve())], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8") as process:
        try:
            hello, _ = exchange(process, packets[0])
            require(hello["protocol_version"] == 1 and hello["region"] == "tw" and hello["scenario_id"] == 11,
                    "启动握手不符")
            for number, request in enumerate(packets[1:-1], 1):
                answer, elapsed = exchange(process, request)
                stage = request["correlation"]["stage"]
                source = answer["decision_source"]
                require(source in ("search", "baseline", "forced_single"), "未知决策来源")
                require(source == "forced_single" or source == ("search" if request["search"]["search_n"] else "baseline"),
                        "预算与决策来源不符")
                try:
                    (verify_plan if stage == "plan" else verify_train)(request, answer)
                except ValueError as exc:
                    raise ValueError(f"{request['id']} {exc}") from exc
                sources[source] += 1
                decisions.append(answer)
                key = "forced" if source == "forced_single" else stage
                durations[key].append(elapsed)
                # 用同一进程经历其他局后重问，直接比较动作、分数、样本数与其他非计时字段。
                if request["state"]["turn"] in (3, 24, 32, 65):
                    repeat.setdefault((key, request["state"]["turn"]), (request, answer))
                if number % 83 == 0:
                    print(f"已通过 {number} 次决策", flush=True)
            for request, expected in repeat.values():
                actual, _ = exchange(process, request)
                require(actual == expected, f"{request['id']} 重问结果不一致")
            exchange(process, packets[-1])
            process.stdin.close()
            require(process.wait(timeout=10) == 0 and not process.stdout.read(), "退出状态或额外输出异常")
        finally:
            if process.poll() is None:
                process.kill()
    print(f"通过 {dict(sources)}，跨局后重问 {len(repeat)} 次非计时字段一致。")
    for kind, samples in durations.items():
        p95 = sorted(samples)[(95 * len(samples) - 1) // 100]
        print(f"{kind} {len(samples)} 次，含 IPC 墙钟均值 {statistics.mean(samples):.2f} ms，"
              f"中位 {statistics.median(samples):.2f} ms，P95 {p95:.2f} ms")
    return decisions


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--umaapi-root", type=Path, required=True)
    parser.add_argument("--master-db", type=Path)
    parser.add_argument("--search-n", type=int, default=32)
    parser.add_argument("--threads", type=int, default=16)
    parser.add_argument("--compare-threads", type=int, help="用第二个进程逐帧比较不同线程数下的非计时响应")
    parser.add_argument("--bridge", type=Path, default=ROOT / "target/release/island-bridge.exe")
    parser.add_argument("--export", type=Path, help="只导出到 logs/ 下的新 JSONL 文件，不启动子进程")
    args = parser.parse_args()
    require(0 <= args.search_n <= 4096 and args.threads > 0, "搜索预算或线程数无效")
    api = load_exporter(args.umaapi_root)
    requests = export_requests(args, api)
    verify_excerpts(requests, api)
    packets = [dict(id="init", cmd="init", region="tw", scenario_id=11, protocol_version=1,
                    data_root=str(ROOT / "data"), threads=args.threads), *requests,
               dict(id="shutdown", cmd="shutdown")]
    actions = [q for q in requests if q["cmd"] == "decide_train"]
    panels = sum(len(q["observed_panels"]) for q in actions)
    false_enabled = [q for q in actions if not q["observed_panels"] and 3101 in q["home_constraints"]["enabled_commands"]]
    false_31 = sum(q["state"]["turn"] == 31 for q in false_enabled)
    require((len(actions), len(requests), panels, len(false_enabled), false_31) == (468, 498, 2124, 34, 4),
            "样本覆盖发生变化")
    print(f"{len(actions)} 次行动，{len(requests) - len(actions)} 次规划，{panels} 项观测，"
          f"{len(false_enabled)} 次岛训假亮（T31 有 {false_31} 次）。N={args.search_n}，线程数 {args.threads}。",
          flush=True)
    if args.export:
        path = args.export.resolve()
        require(path.is_relative_to((ROOT / "logs").resolve()), "导出路径须位于 logs/ 内")
        with path.open("x", encoding="utf-8", newline="\n") as f:
            f.writelines(map(line, packets))
        print(path)
    else:
        expected = replay(args.bridge, packets)
        if args.compare_threads is not None:
            require(args.compare_threads > 0, "对照线程数无效")
            print(f"对照组使用 {args.compare_threads} 线程。", flush=True)
            packets[0]["threads"] = args.compare_threads
            actual = replay(args.bridge, packets)
            for left, right in zip(expected, actual, strict=True):
                require(left == right, f"{left['id']} 不同线程数的响应不一致")
            print(f"两个进程共 {len(actual)} 个决策的非计时字段全部一致。")


if __name__ == "__main__":
    main()
