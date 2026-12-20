use island_core::{IslandConfig, IslandData, IslandSearchTrainer, IslandTrainer, Stage, build_game, testing};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai::Config;
use umaai_core::Data;

use super::*;

#[test]
fn luck_z_serializes_rounded_zero_without_a_sign() {
    for value in [-0.00049, -0.0, 0.0, 0.00049] {
        assert_eq!(json!(rounded_z(value)).to_string(), "0.0");
    }
    assert_eq!(rounded_z(-0.0005), -0.001);
    assert_eq!(rounded_z(0.0005), 0.001);
}

fn root(day: i32, stage: Stage) -> Result<IslandGame> {
    // 与同进程的 Engine::online 使用相同的全局数据源。
    let dir = testing::data_dir().canonicalize()?;
    Data::init(&dir)?;
    let mut cfg = Config::load_from_data_root(&dir, None)?;
    cfg.sim.uma = 102902;
    cfg.sim.cards = vec![302604, 300624, 302634, 300194, 300440, 302574];
    let mut game = build_game(&cfg, IslandData::load(dir)?.into())?;
    game.set_rule_master(cfg.sim.seed);
    let mut rng = StdRng::seed_from_u64(15);
    while game.turn() + 1 != day || game.stage() != stage.into() {
        game.run_stage(&IslandTrainer::default(), &mut rng)?;
        assert!(game.next());
    }
    Ok(game)
}

fn observe(game: &IslandGame, actions: &[Action]) -> Result<Observation> {
    let mut config = IslandConfig::default();
    config.search.search_n = 2;
    let trainer = IslandSearchTrainer::new(config)?;
    let result = trainer.search_online(game, actions, &mut StdRng::seed_from_u64(11))?;
    Observation::new(game, actions, &result.output, result.hand_index, result.recheck)
}

pub(crate) fn training(day: i32) -> Result<Observation> {
    observe(&root(day, Stage::Train)?, &[Action::Train(0), Action::Train(1)])
}

fn advance(session: &Session, obs: Observation, pioneer: &Value) -> Result<(Session, Value)> {
    let mut extra = json!({});
    let next = session.prepare(obs, pioneer, &mut extra)?.context("应进入新决策点")?;
    Ok((next, extra))
}

#[test]
fn buying_skills_replaces_the_current_observation_and_reentry_is_idempotent() -> Result<()> {
    let mut first = training(1)?;
    first.candidates[0].1 = 16_000.0;
    first.candidates[1].1 = 16_125.0;
    let (session, _) = advance(&Session::new()?, first, &Value::Null)?;
    let pioneer = json!({"history": {"actions": [{"turn": 1, "command_id": 101}]}});
    let mut game = root(2, Stage::Train)?;
    let actions = [Action::Train(0), Action::Train(1)];
    let (session, original) = advance(&session, observe(&game, &actions)?, &pioneer)?;
    assert_eq!(original["regret_total"], 125);
    assert_eq!(original["luck"]["mid_entry"], false);
    let mut repeated = json!({});
    assert!(
        session
            .prepare(observe(&game, &actions)?, &pioneer, &mut repeated)?
            .is_none()
    );
    let mut expected = original.clone();
    expected["luck"]["reused"] = json!(true);
    assert_eq!(repeated, expected);

    game.uma_mut().skill_pt -= 50;
    game.uma_mut().skill_score += 200;
    let (session, updated) = advance(&session, observe(&game, &actions)?, &pioneer)?;
    assert_eq!(updated["luck"]["reused"], false);
    assert_eq!(updated["luck"]["previous_pair"], original["luck"]["previous_pair"]);
    assert_eq!(updated["skill_gain_total"], original["skill_gain_total"]);
    assert_eq!(updated["regret_total"], 125);
    let basis = &updated["luck"]["hand_official_score"];
    assert_ne!(basis, &original["luck"]["hand_official_score"]);
    let actual = updated["luck"]["previous_pair"]["actual_official_score"]
        .as_f64()
        .context("缺少上次实选均分")?;
    let delta = (basis.as_f64().context("缺少当前基策均分")? - actual).round() as i64;
    assert_eq!(updated["pure_luck_delta"], delta);
    assert_eq!(updated["pure_luck_total"], delta);

    let (_, reset) = advance(&session, training(1)?, &Value::Null)?;
    assert_eq!(reset["luck"]["previous_choice"], "start");
    assert!(reset["pure_luck_delta"].is_null());
    for key in ["pure_luck_total", "skill_gain_total", "regret_total"] {
        assert_eq!(reset[key], 0);
    }
    Ok(())
}

#[test]
fn failed_review_reports_the_error_and_the_following_segment_can_settle() -> Result<()> {
    let mut obs = training(4)?;
    // 构造展示候选多出一行的异常，复评必须拒绝越界下标。
    obs.candidates.push((Choice::Command(701, None), 100.0));
    let (session, first) = advance(&Session::new()?, obs, &Value::Null)?;
    assert_eq!(first["luck"]["mid_entry"], true);
    let actions = |day: u8, id: u16| json!({"history": {"actions": [{"turn": day, "command_id": id}]}});
    let (session, skipped) = advance(&session, training(5)?, &actions(4, 701))?;
    assert_eq!(skipped["luck"]["previous_choice"], "unavailable");
    assert!(skipped["luck"]["previous_error"].is_string());
    assert!(skipped["luck"]["previous_pair"].is_null());
    assert!(skipped["pure_luck_delta"].is_null());
    let (_, next) = advance(&session, training(6)?, &actions(5, 101))?;
    assert_eq!(next["luck"]["previous_index"], 0);
    assert!(next["luck"].get("previous_error").is_none());
    assert!(next["pure_luck_delta"].is_number());
    Ok(())
}

#[test]
fn history_corrections_replace_only_the_last_interval_on_the_same_root() -> Result<()> {
    let mut first = training(1)?;
    first.candidates[0].1 = 14_000.0;
    first.candidates[1].1 = 14_250.0;
    let (start, _) = advance(&Session::new()?, first, &Value::Null)?;
    let current = Arc::new(training(2)?);
    let submit = |session: &Session, id: u16| -> Result<(Session, Value)> {
        let pioneer = json!({"history": {"actions": [{"turn": 1, "command_id": id}]}});
        let mut extra = json!({});
        let next = session
            .prepare(current.clone(), &pioneer, &mut extra)?
            .context("应更新实选归因")?;
        assert_eq!(extra["luck"]["reused"], false);
        Ok((next, extra))
    };
    let mut missing = json!({});
    let gap = start
        .prepare(current.clone(), &Value::Null, &mut missing)?
        .context("缺少断档观测")?;
    assert_eq!(missing["luck"]["previous_choice"], "unmatched");
    let (filled, filled_output) = submit(&gap, 101)?;
    assert_eq!(filled_output["luck"]["previous_index"], 0);
    assert_eq!(filled_output["regret_total"], 250);
    let (corrected, corrected_output) = submit(&filled, 105)?;
    assert_eq!(corrected_output["luck"]["previous_index"], 1);
    assert_eq!(corrected_output["regret_total"], 0);
    assert_eq!(corrected_output, submit(&start, 105)?.1);
    assert_eq!(filled_output, submit(&corrected, 101)?.1);

    let evidence = json!({"history": {"actions": [{"turn": 1, "command_id": 105}]}});
    let mut repeated = json!({});
    assert!(corrected.prepare(current.clone(), &evidence, &mut repeated)?.is_none());
    assert_eq!(repeated["luck"]["reused"], true);
    assert_eq!(repeated["pure_luck_total"], corrected_output["pure_luck_total"]);
    Ok(())
}

#[test]
fn discarded_recheck_cannot_lock_the_actual_choice_or_accumulate_luck() -> Result<()> {
    let (session, _) = advance(&Session::new()?, training(1)?, &Value::Null)?;
    let actions = |id: u16| json!({"history": {"actions": [{"turn": 1, "command_id": id}]}});
    // 会话未提交本次 prepare 的返回值，模拟复评期间切帧。
    let (_, stale) = advance(&session, training(2)?, &actions(101))?;
    assert_eq!(stale["luck"]["previous_index"], 0);
    let (_, latest) = advance(&session, training(2)?, &actions(105))?;
    let (control, _) = advance(&Session::new()?, training(1)?, &Value::Null)?;
    let (_, expected) = advance(&control, training(2)?, &actions(105))?;
    assert_eq!(latest["luck"]["previous_index"], 1);
    assert_eq!(latest, expected);
    Ok(())
}

#[test]
fn regret_uses_the_largest_official_mean_even_when_the_search_picks_another_action() -> Result<()> {
    let mut obs = training(1)?;
    obs.chosen = 0;
    obs.candidates[0].1 = 14_000.0;
    obs.candidates[1].1 = 14_250.0;
    assert_eq!(obs.input()?.best_official_score, 14_250.0);
    let (session, _) = advance(&Session::new()?, obs, &Value::Null)?;
    let pioneer = json!({"history": {"actions": [{"turn": 1, "command_id": 101}]}});
    let (_, extra) = advance(&session, training(2)?, &pioneer)?;
    assert_eq!(extra["luck"]["previous_choice"], "recommended");
    assert_eq!(extra["regret_total"], 250);
    Ok(())
}

#[test]
fn reordered_plan_matches_the_old_root_and_reuses_an_unlisted_hand() -> Result<()> {
    let game = root(3, Stage::Plan)?;
    let plans = [
        Action::Plan(BuildPlan::ordered(&[10610, 10110, 10210])?),
        Action::Plan(BuildPlan::ordered(&[10610, 10110, 10310])?),
    ];
    for listed in [true, false] {
        let mut obs = observe(&game, &plans)?;
        let Choice::Plan(hand) = obs.hand else {
            anyhow::bail!("基策应为建设计划");
        };
        let mut targets = hand.targets().to_vec();
        targets.swap(1, 2);
        let rows = targets.iter().enumerate().map(|(index, &id)| {
            json!({"priority": index + 1, "facility_id": id / 100, "prev_state_id": id - 10, "target_state_id": id})
        }).collect::<Vec<_>>();
        let pioneer = json!({"pioneer_data_set": {"check_point_info_array": [], "planning_info_array": rows}});
        if !listed {
            // 固定淘汰基策的展示结果，不依赖粗筛对两份计划的随机排序。
            obs.candidates.retain(|(choice, _)| *choice != obs.hand);
            obs.chosen = 0;
            obs.candidates[0].1 = 99_999.0;
        }
        let expected = obs.candidates.iter().position(|(choice, _)| *choice == obs.hand);
        let (current, _) = advance(&Session::new()?, obs, &Value::Null)?;
        let (_, extra) = advance(&current, training(3)?, &pioneer)?;
        let luck = &extra["luck"];
        assert_eq!(luck["previous_index"], json!(expected));
        assert_eq!(luck["previous_pair"]["same_as_hand"], true);
        assert_eq!(luck["previous_pair"]["total_samples"], 1);
        assert!(extra["pure_luck_delta"].is_number());
        assert_eq!(extra["skill_gain_total"], 0);
        if !listed {
            assert_eq!(extra["regret_total"], 0);
        }
    }
    Ok(())
}

#[test]
fn unobserved_planning_breaks_the_interval_before_settling_a_known_action() -> Result<()> {
    let (session, _) = advance(&Session::new()?, training(2)?, &Value::Null)?;
    let actions = json!({"history": {"actions": [{"turn": 2, "command_id": 101}]}});
    let (_, extra) = advance(&session, training(3)?, &actions)?;
    assert_eq!(extra["luck"]["previous_choice"], "unmatched");
    assert!(extra["pure_luck_delta"].is_null());
    assert_eq!(extra["skill_gain_total"], 0);
    Ok(())
}

#[test]
fn only_confirmed_goal_races_bridge_a_gap_and_rewinding_to_one_resets_luck() -> Result<()> {
    let game = root(12, Stage::Plan)?;
    let plan = || observe(&game, &game.list_actions()?[..2]);
    let program = game.last_race().context("缺少 T12 目标赛")?.program_id;
    let first = json!({"turn": 11, "command_id": 101});
    let race = json!({"turn": 12, "command_id": 401, "program_id": program});
    let mut prior = training(11)?;
    let mut next = plan()?;
    for missing in [
        json!([]),
        json!([{"turn": 12, "command_id": 101}]),
        json!([{"turn": 12, "command_id": 401, "program_id": 99999}]),
        json!([race, race]),
    ] {
        assert!(!next.follows(&prior, &json!({"history": {"actions": missing}}), &BTreeMap::new()));
    }
    let pioneer = json!({"history": {"actions": [first, race]}});
    assert!(next.follows(&prior, &pioneer, &BTreeMap::new()));
    prior.position = DecisionPoint::new(1, false).context("缺少 T2 行动")?;
    next.position = DecisionPoint::new(2, true).context("缺少 T3 规划")?;
    assert!(next.follows(&prior, &Value::Null, &BTreeMap::new()));
    let (mut session, _) = advance(&Session::new()?, training(11)?, &Value::Null)?;
    session.forced(11, false, Some(program));
    assert_eq!(session.forced_races.get(&12), Some(&program));
    let (mut session, extra) = advance(&session, plan()?, &pioneer)?;
    assert!(extra["pure_luck_delta"].is_number());
    session.forced(11, false, Some(program));
    assert!(session.forced_races.is_empty());
    assert!(session.pending.is_none());
    assert!(session.tracker.snapshot().is_none());
    Ok(())
}

#[test]
fn confirmed_ura_goal_race_bridges_two_training_turns() -> Result<()> {
    let before = root(73, Stage::Train)?;
    let after = root(75, Stage::Train)?;
    let actions = [Action::Train(0), Action::Train(1)];
    let qualifier = after.last_race().context("缺少 T74 URA 预选赛")?.program_id;
    let pioneer = json!({
        "history": {
            "actions": [
                {"turn": 73, "command_id": 3601},
                {"turn": 74, "command_id": 401, "program_id": qualifier},
            ]
        }
    });
    let (session, _) = advance(&Session::new()?, observe(&before, &actions)?, &Value::Null)?;
    let (_, bridged) = advance(&session, observe(&after, &actions)?, &pioneer)?;
    assert_eq!(bridged["luck"]["previous_index"], 0);
    assert!(bridged["pure_luck_delta"].is_number());
    Ok(())
}

#[test]
fn interrupted_session_still_resets_on_same_turn_rewind() -> Result<()> {
    let game = root(24, Stage::Plan)?;
    let plan = observe(&game, &game.list_actions()?[..2])?;
    let (mut session, _) = advance(&Session::new()?, plan, &Value::Null)?;
    session.interrupt();
    assert!(session.pending.is_none());
    assert!(session.tracker.snapshot().is_some());

    let mut via_forced = Session {
        tracker: session.tracker.clone(),
        pending: None,
        last_position: session.last_position,
        forced_races: BTreeMap::new(),
    };
    via_forced.forced(23, false, None);
    assert!(via_forced.tracker.snapshot().is_none());
    assert!(via_forced.last_position.is_none());

    let (rewound, extra) = advance(&session, training(24)?, &Value::Null)?;
    assert_eq!(extra["luck"]["previous_choice"], "start");
    assert!(extra["pure_luck_delta"].is_null());
    assert_eq!(extra["pure_luck_total"], 0);
    assert_eq!(rewound.last_position, DecisionPoint::new(23, false));
    Ok(())
}
