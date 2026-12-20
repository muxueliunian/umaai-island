//! 用完整插件帧验证最近一次搜索的复用边界。搜索次数取自实际入口，不由分数是否相同推断。

use super::*;

fn raw(frame: &Value) -> RawFrame {
    RawFrame {
        kind: FrameKind::ThisTurn,
        contents: frame.to_string(),
    }
}

fn replay(frames: &[&Value]) -> Result<(Vec<Value>, usize)> {
    let engine = Engine::online(&island_core::testing::data_dir(), Some(7), Some(2))?;
    let mut session = Session::new(None)?;
    let mut out = Vec::new();
    let mut display = display::Display::start(&mut out, true, false)?;
    for frame in frames {
        let decision = session
            .process(&raw(frame), &engine, &mut display)
            .context("回放中缺少帧结果")?;
        display.write(&decision)?;
    }
    let mut lines = std::str::from_utf8(&out)?.lines();
    let connected: Value = serde_json::from_str(lines.next().context("缺少握手")?)?;
    assert_eq!(connected["event"], "connected");
    let results = lines
        .map(serde_json::from_str)
        .collect::<serde_json::Result<Vec<_>>>()?;
    assert_eq!(results.len(), frames.len());
    Ok((results, session.search_count()))
}

fn assert_search(result: &Value, reused: bool) {
    assert_eq!(result["type"], "decision", "{result}");
    let extra = &result["scenario_extra"];
    assert_eq!(extra["decision_source"], "search", "{result}");
    assert_eq!(extra["diagnostics"]["search_reused"] == true, reused, "{result}");
}

fn story_event() -> Value {
    let mut frame = pending_event();
    let choices = [10, 20].map(
        |pt| json!([{"Option": format!("选{pt}"), "SuccessEffectValue": {"Values": [0, 0, 0, 0, 0, pt, 0, 0, 0, 0]}}]),
    );
    frame["baseGame"]["story"] = json!({"Id": 2, "Name": "初次", "Choices": choices});
    frame
}

fn reward(display: u32, key: u32, amount: u32) -> Value {
    json!({"display_id": display, "effect_value_0": key, "effect_value_1": amount, "effect_value_2": 0})
}

fn preview_event() -> Value {
    let mut frame = story_event();
    frame["baseGame"]["story"]["Name"] = json!("更新");
    frame["baseGame"]["story"]["Choices"][0][0]["Option"] = json!("更新选项");
    frame["pioneer"]["event"]["choice_reward_array"] = json!([
        {"select_index": 2, "gain_param_array": [reward(1, 30, 20)]},
        {"select_index": 1, "gain_param_array": [reward(1, 30, 10)]}
    ]);
    frame
}

#[test]
fn identical_effects_reuse_search_but_publish_the_current_event_presentation() -> Result<()> {
    let initial = story_event();
    let preview = preview_event();
    let mut changed = preview.clone();
    changed["pioneer"]["event"]["choice_reward_array"][0]["gain_param_array"][0]["effect_value_1"] = json!(30);
    let (rows, searches) = replay(&[&initial, &initial, &preview, &preview, &changed, &preview])?;
    for (i, row) in rows.iter().enumerate() {
        assert_search(row, (1..=3).contains(&i));
    }
    assert_eq!(searches, 3);
    for row in &rows[1..4] {
        for key in ["action_index", "candidate_scores", "candidate_n"] {
            assert_eq!(row[key], rows[0][key]);
        }
        assert_eq!(
            row["scenario_extra"]["diagnostics"]["candidates"],
            rows[0]["scenario_extra"]["diagnostics"]["candidates"]
        );
    }
    let before = &rows[0]["scenario_extra"];
    let after = &rows[2]["scenario_extra"];
    assert_eq!(before["has_preview"], false);
    assert_eq!(after["has_preview"], true);
    assert_eq!(after["story_id"], 2);
    assert_eq!(after["story_title"], "更新");
    assert_eq!(rows[2]["candidate_descriptions"][0], "选项 1  更新选项");
    assert!(before["diagnostics"]["warnings"].to_string().contains("URA"));
    assert!(!after["diagnostics"]["warnings"].to_string().contains("URA"));
    assert_eq!(after["effects"], json!(["技能Pt+10", "技能Pt+20"]));
    assert_eq!(rows[4]["scenario_extra"]["effects"][1], "技能Pt+30");
    Ok(())
}

#[test]
fn extra_training_matches_the_same_rewards_in_a_different_preview_order() -> Result<()> {
    let mut first = pending_event();
    first["pioneer"]["chara_info"]["vital"] = json!(60);
    first["pioneer"]["event"]["event_id"] = json!(7017);
    first["pioneer"]["event"]["last_command_id"] = json!(102);
    let mut preview = first.clone();
    preview["pioneer"]["event"]["choice_reward_array"] = json!([
        {"select_index": 2, "gain_param_array": [reward(1, 10, 5)]},
        {"select_index": 1, "gain_param_array": [reward(4, 9002, 5), reward(19, 5, 0), reward(2, 10, 5)]}
    ]);
    let (rows, searches) = replay(&[&first, &preview])?;
    assert_search(&rows[0], false);
    assert_search(&rows[1], true);
    assert_eq!(searches, 1);
    assert_eq!(rows[1]["scenario_extra"]["has_preview"], true);
    assert_eq!(
        rows[0]["scenario_extra"]["effects"],
        rows[1]["scenario_extra"]["effects"]
    );
    assert_eq!(rows[0]["candidate_scores"], rows[1]["candidate_scores"]);
    Ok(())
}

#[test]
fn equal_effects_cannot_hide_a_changed_button_mapping_or_player_state() -> Result<()> {
    let first = preview_event();
    let mut remapped = first.clone();
    let event = &mut remapped["pioneer"]["event"];
    event["choice_numbers"] = json!([2, 1]);
    event["choice_reward_array"][0]["select_index"] = json!(1);
    event["choice_reward_array"][1]["select_index"] = json!(2);
    let mut changed = remapped.clone();
    changed["pioneer"]["chara_info"]["vital"] = json!(70);
    let (rows, searches) = replay(&[&first, &remapped, &changed])?;
    for row in &rows {
        assert_search(row, false);
        assert_eq!(row["scenario_extra"]["effects"], rows[0]["scenario_extra"]["effects"]);
    }
    assert_eq!(rows[1]["scenario_extra"]["choice_numbers"], json!([2, 1]));
    assert_eq!(searches, 3);
    Ok(())
}

#[test]
fn invalid_event_material_cannot_mask_an_invalid_game_or_fall_back_to_ura() -> Result<()> {
    let mut broken = preview_event();
    broken["pioneer"]["event"]["choice_reward_array"][0]["gain_param_array"][0]
        .as_object_mut()
        .context("缺少奖励")?
        .remove("effect_value_2");
    let mut conflict = broken.clone();
    conflict["pioneer"]["chara_info"]["vital"] = json!(-1);
    let mut bad_story = story_event();
    bad_story["baseGame"]["story"]["Choices"][0][0]["SuccessEffectValue"]["Values"] = json!("?");
    let (rows, searches) = replay(&[&broken, &conflict, &bad_story])?;
    assert_eq!(searches, 0);
    for (index, preview) in [(0, true), (2, false)] {
        let row = &rows[index];
        assert_eq!(row["type"], "info", "{row}");
        assert_eq!(row["event"], "frame_skipped");
        assert_eq!(row["event_id"], 1);
        assert_eq!(row["story_id"], 2);
        assert_eq!(row["choice_numbers"], json!([1, 2]));
        assert_eq!(row["has_preview"], preview);
        assert_eq!(row["after_action"], true);
    }
    assert_eq!(rows[1]["type"], "error");
    assert_eq!(rows[1]["error"]["kind"], "constraint_conflict");
    Ok(())
}

#[test]
fn errors_skips_new_event_instances_and_new_games_invalidate_the_last_search() -> Result<()> {
    let valid = preview_event();
    let mut invalid = valid.clone();
    invalid["pioneer"]["chara_info"]["vital"] = json!(-1);
    let missing = pending_event();
    let mut another = valid.clone();
    another["pioneer"]["event"]["event_id"] = json!(3);
    let mut next_game = another.clone();
    next_game["baseGame"]["single_mode_chara_id"] = json!(8);
    let (rows, searches) = replay(&[&valid, &invalid, &valid, &missing, &valid, &another, &next_game])?;
    assert_eq!(rows[1]["type"], "error");
    assert_eq!(rows[1]["error"]["kind"], "constraint_conflict");
    assert_eq!(rows[3]["event"], "frame_skipped");
    for index in [0, 2, 4, 5, 6] {
        assert_search(&rows[index], false);
    }
    assert_eq!(rows[5]["scenario_extra"]["event_id"], 3);
    assert_eq!(rows[6]["scenario_extra"]["single_mode_chara_id"], 8);
    assert_eq!(searches, 5);
    Ok(())
}

// 只允许普通外出和休息，五训位置仍随帧提供，双检的可执行训练面板为空。
fn action_frame() -> Value {
    let mut frame = pending_event();
    frame["baseGame"]["source"] = json!("train");
    frame["baseGame"]["storyId"] = Value::Null;
    frame["baseGame"]["isAfterTraining"] = json!(false);
    frame["pioneer"]["event"] = Value::Null;
    frame["pioneer"]["stage"] = json!("train");
    frame["pioneer"]["chara_info"]["playing_state"] = json!(1);
    let commands = [101, 105, 102, 103, 106, 301, 701].map(|id| {
        json!({
            "command_id": id, "command_type": 1, "is_enable": u8::from(id >= 301), "failure_rate": 0,
            "training_partner_array": [], "tips_event_partner_array": [], "params_inc_dec_info_array": []
        })
    });
    frame["pioneer"]["home_info"]["command_info_array"] = json!(commands);
    frame
}

#[test]
fn a_conditional_race_needs_the_forced_frame_as_well_as_the_result() -> Result<()> {
    // T70 节目 79 既可自选，又可由路线行 627 指定为目标赛。
    let frame = |day: u8, forced: bool| -> Result<Value> {
        let mut frame = action_frame();
        frame["baseGame"]["turn"] = json!(day - 1);
        frame["baseGame"]["umaId"] = json!(106201);
        let p = &mut frame["pioneer"];
        p["chara_info"]["turn"] = json!(day);
        p["chara_info"]["card_id"] = json!(106201);
        p["chara_info"]["route_id"] = json!(50);
        p["chara_info"]["fans"] = json!(100000);
        if forced {
            p["chara_info"]["route_race_id_array"] = json!([627]);
        }
        if day == 70 {
            p["race_condition_array"] = json!([{"program_id": 79}]);
            let commands = p["home_info"]["command_info_array"]
                .as_array_mut()
                .context("缺少主页指令")?;
            commands.push(json!({
                "command_id": 401, "command_type": 4, "is_enable": 1, "failure_rate": 0,
                "training_partner_array": [], "tips_event_partner_array": [], "params_inc_dec_info_array": []
            }));
        }
        let island = &mut p["pioneer_data_set"];
        island["pioneer_info"] = json!({"planning_cost": 0, "pioneer_pt": 0, "gain_shima_training_pt_array": [0, 0]});
        island["check_point_info_array"] = (1..=5)
            .map(|period| json!({"check_point_type": period, "result_state": 1}))
            .collect();
        island["evaluation_info_array"] = (7..=12)
            .map(|id| json!({"target_id": id, "chara_id": id, "is_pioneer_team": 1}))
            .collect();
        let races = [
            (12, 1065),
            (23, 623),
            (31, 163),
            (34, 166),
            (44, 168),
            (52, 25),
            (56, 4),
            (60, 74),
            (70, 79),
        ];
        p["history"]["race_history"] = races
            .into_iter()
            .filter(|&(turn, _)| turn < day)
            .map(|(turn, id)| json!({"turn": turn, "program_id": id, "result_rank": 1}))
            .collect();
        if day == 71 {
            p["history"]["actions"] = json!([
                {"turn": 69, "command_id": 701}, {"turn": 70, "command_id": 401, "program_id": 79}
            ]);
        }
        Ok(frame)
    };
    let start = frame(69, false)?;
    let goal = frame(70, true)?;
    let after = frame(71, false)?;
    let (gap, _) = replay(&[&start, &after])?;
    let extra = &gap[1]["scenario_extra"];
    assert_eq!(extra["luck"]["previous_choice"], "unmatched", "{gap:?}");
    assert!(extra["pure_luck_delta"].is_null());
    let (observed, _) = replay(&[&start, &goal, &after])?;
    assert_eq!(observed[1]["scenario_extra"]["decision_source"], "forced_single");
    assert!(observed[2]["scenario_extra"]["pure_luck_delta"].is_number());
    Ok(())
}

#[test]
fn home_command_order_does_not_change_the_replayed_root() -> Result<()> {
    let first = action_frame();
    let mut reordered = first.clone();
    reordered["pioneer"]["home_info"]["command_info_array"]
        .as_array_mut()
        .context("缺少主页指令")?
        .reverse();
    let (rows, searches) = replay(&[&first, &reordered])?;
    assert_eq!(searches, 1);
    assert_search(&rows[1], true);
    assert_eq!(rows[0]["candidate_descriptions"], rows[1]["candidate_descriptions"]);
    assert_eq!(rows[1]["scenario_extra"]["luck"]["reused"], true);
    Ok(())
}

#[test]
fn corrected_history_reuses_the_search_and_only_replaces_the_luck_interval() -> Result<()> {
    let first = action_frame();
    let mut missing = first.clone();
    missing["baseGame"]["turn"] = json!(1);
    missing["pioneer"]["chara_info"]["turn"] = json!(2);
    let mut complete = missing.clone();
    complete["pioneer"]["history"]["actions"] = json!([{"turn": 1, "command_id": 701}]);
    let (rows, searches) = replay(&[&first, &missing, &complete, &complete])?;
    let (direct, _) = replay(&[&first, &complete])?;
    assert_eq!(searches, 2);
    assert_search(&rows[2], true);
    assert_eq!(rows[1]["scenario_extra"]["luck"]["previous_choice"], "unmatched");
    assert_eq!(rows[2]["scenario_extra"]["luck"]["reused"], false);
    assert_eq!(rows[3]["scenario_extra"]["luck"]["reused"], true);
    for row in &rows[2..] {
        let current = &row["scenario_extra"];
        assert!(current["pure_luck_delta"].is_number(), "{row}");
        for name in ["pure_luck_total", "pure_luck_delta", "skill_gain_total", "regret_total"] {
            assert_eq!(current[name], direct[1]["scenario_extra"][name]);
        }
    }
    Ok(())
}

#[test]
fn buying_skills_replaces_the_action_root_and_repeats_never_double_count_luck() -> Result<()> {
    let first = action_frame();
    let mut bought = first.clone();
    bought["baseGame"]["skillScore"] = json!(150);
    bought["pioneer"]["chara_info"]["skill_point"] = json!(20);
    bought["pioneer"]["chara_info"]["skill_array"] = json!([{"skill_id": 10071}]);
    bought["pioneer"]["history"]["skill_pt_spent"] = json!(100);
    let mut next = bought.clone();
    next["baseGame"]["turn"] = json!(1);
    next["pioneer"]["chara_info"]["turn"] = json!(2);
    next["pioneer"]["history"]["actions"] = json!([{"turn": 1, "command_id": 701}]);
    let (rows, searches) = replay(&[&first, &first, &bought, &next, &next])?;
    for (i, row) in rows.iter().enumerate() {
        assert_search(row, i == 1 || i == 4);
        assert_eq!(row["decision_kind"], "train");
    }
    assert_eq!(searches, 3);
    let before = &rows[3]["scenario_extra"];
    let after = &rows[4]["scenario_extra"];
    assert_eq!(rows[2]["scenario_extra"]["luck"]["previous_choice"], "start");
    assert!(before["pure_luck_delta"].is_number(), "{before}");
    assert_eq!(after["luck"]["reused"], true);
    assert_eq!(before["luck"]["previous_pair"], after["luck"]["previous_pair"]);
    for field in ["pure_luck_total", "pure_luck_delta", "skill_gain_total", "regret_total"] {
        assert_eq!(before[field], after[field], "{field}");
    }
    Ok(())
}

#[test]
fn live_repeats_suppress_duplicate_output_and_still_honor_submission() -> Result<()> {
    let dir = TestDir::new("reuse")?;
    let engine = Engine::online(&island_core::testing::data_dir(), Some(7), Some(2))?;
    let mut session = Session::new(Some(dir.0.clone()))?;
    let mut out = Vec::new();
    let mut display = display::Display::start(&mut out, false, true)?;
    let file = dir.0.join(FRAME_THIS_TURN);
    let first = raw(&story_event());
    let preview = raw(&preview_event());
    for frame in [&first, &first, &preview, &preview] {
        fs::write(&file, &frame.contents)?;
        if let Some(decision) = session.process(frame, &engine, &mut display) {
            assert_eq!(decision.payload["type"], "decision", "{}", decision.payload);
            display.write(&decision)?;
        }
    }
    let stamp = file.metadata()?.modified()?.duration_since(SystemTime::UNIX_EPOCH)?;
    let marker = json!({
        "schema": 1, "single_mode_chara_id": 7, "turn": 0, "event_id": 1, "story_id": 2,
        "frame_mtime_ns": u64::try_from(stamp.as_nanos())?
    });
    fs::write(dir.0.join("pioneer_event_submitted.json"), marker.to_string())?;
    assert!(session.process(&preview, &engine, &mut display).is_none());
    assert_eq!(session.search_count(), 1);
    let text = String::from_utf8(out)?;
    assert_eq!(text.matches("第 7 局").count(), 1, "{text}");
    assert_eq!(text.matches("── T01 ").count(), 1, "{text}");
    assert_eq!(text.matches("▶ ").count(), 1, "{text}");
    assert_eq!(text.matches("奖励预览已确认").count(), 1, "{text}");
    assert_eq!(text.matches("更新选项").count(), 1, "{text}");
    assert!(text.matches("AI计算中").count() <= 1, "{text}");
    Ok(())
}

#[test]
fn the_latest_frame_owns_the_result_when_a_preview_arrives_during_search() -> Result<()> {
    let dir = TestDir::new("in-flight")?;
    let file = dir.0.join(FRAME_THIS_TURN);
    let engine = Engine::online(&island_core::testing::data_dir(), Some(7), Some(2))?;
    let first = story_event();
    for equivalent in [true, false] {
        let mut session = Session::new(Some(dir.0.clone()))?;
        let mut next = preview_event();
        if !equivalent {
            next["pioneer"]["event"]["choice_reward_array"][0]["gain_param_array"][0]["effect_value_1"] = json!(50);
        }
        fs::write(&file, first.to_string())?;
        let mut out = Vec::new();
        let mut display = display::Display::start(&mut out, false, true)?;
        let stale = session
            .accept(&raw(&first), &first, &engine, |id, preview| {
                display.preview(id, preview)?;
                fs::write(&file, next.to_string())?;
                Ok(())
            })
            .map_err(|e| anyhow::anyhow!(e.message))?;
        assert!(stale.is_none() && session.active.is_none());
        display.clear_progress()?;
        let decision = session
            .process(&raw(&next), &engine, &mut display)
            .context("未展示最新帧")?;
        assert_search(&decision.payload, equivalent);
        assert_eq!(session.search_count(), if equivalent { 1 } else { 2 });
        display.write(&decision)?;
        let text = String::from_utf8(out)?;
        assert_eq!(
            text.matches("── T01 ").count(),
            if equivalent { 1 } else { 2 },
            "{text}"
        );
        assert_eq!(text.matches("▶ ").count(), 1, "{text}");
        assert!(text.contains("奖励预览") && text.contains("更新选项"), "{text}");
        assert!(!text.contains("建议不变"), "{text}");
    }
    Ok(())
}

#[test]
fn equivalent_load_during_search_publishes_one_board_and_one_choice() -> Result<()> {
    let dir = TestDir::new("in-flight-board")?;
    let file = dir.0.join(FRAME_THIS_TURN);
    let engine = Engine::online(&island_core::testing::data_dir(), Some(7), Some(2))?;
    let mut session = Session::new(Some(dir.0.clone()))?;
    let mut out = Vec::new();
    let mut display = display::Display::start(&mut out, false, true)?;
    let first = action_frame();
    let mut load = first.clone();
    load["baseGame"]["source"] = json!("load");
    fs::write(&file, first.to_string())?;
    let stale = session
        .accept(&raw(&first), &first, &engine, |id, preview| {
            display.preview(id, preview)?;
            fs::write(&file, load.to_string())?;
            Ok(())
        })
        .map_err(|e| anyhow::anyhow!(e.message))?;
    assert!(stale.is_none());
    display.clear_progress()?;
    let decision = session
        .process(&raw(&load), &engine, &mut display)
        .context("缺少建议")?;
    display.write(&decision)?;
    assert_search(&decision.payload, true);
    assert_eq!(session.search_count(), 1);
    let text = String::from_utf8(out)?;
    for token in ["── T01 ", "体力 100/100", "▶ ", "运气 "] {
        assert_eq!(text.matches(token).count(), 1, "{text}");
    }
    Ok(())
}

#[test]
fn load_reuses_the_last_action_only_until_a_real_rollback() -> Result<()> {
    let mut command = action_frame();
    command["baseGame"]["source"] = json!("command");
    let mut load = command.clone();
    load["baseGame"]["source"] = json!("load");
    let mut next = command.clone();
    next["baseGame"]["turn"] = json!(1);
    next["pioneer"]["chara_info"]["turn"] = json!(2);
    next["pioneer"]["history"]["actions"] = json!([{"turn": 1, "command_id": 701}]);
    let (rows, searches) = replay(&[&command, &load, &next, &load])?;
    assert_eq!(searches, 3);
    for (index, row) in rows.iter().enumerate() {
        assert_search(row, index == 1);
    }
    assert_eq!(rows[1]["scenario_extra"]["luck"]["reused"], true);
    assert_eq!(rows[3]["scenario_extra"]["luck"]["previous_choice"], "start");
    Ok(())
}

#[test]
fn a_superseded_load_of_the_same_board_keeps_the_pending_choice() -> Result<()> {
    let dir = TestDir::new("stale-reload")?;
    let file = dir.0.join(FRAME_THIS_TURN);
    let engine = Engine::online(&island_core::testing::data_dir(), Some(7), Some(2))?;
    let mut session = Session::new(Some(dir.0.clone()))?;
    let mut out = Vec::new();
    let mut display = display::Display::start(&mut out, true, true)?;
    let mut frame = action_frame();
    fs::write(&file, frame.to_string())?;
    let first = session
        .process(&raw(&frame), &engine, &mut display)
        .context("缺少首次建议")?;
    assert_search(&first.payload, false);
    frame["baseGame"]["source"] = json!("load");
    assert!(session.process(&raw(&frame), &engine, &mut display).is_none());
    assert!(session.luck.is_pending_at(0, false));
    frame["pioneer"]["chara_info"]["skill_point"] = json!(50);
    assert!(session.process(&raw(&frame), &engine, &mut display).is_none());
    assert!(!session.luck.is_pending_at(0, false));
    assert_eq!(session.search_count(), 1);
    Ok(())
}
