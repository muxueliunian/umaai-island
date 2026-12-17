use std::sync::Arc;

use anyhow::Result;
use serde_json::{Value, json};
use umaai::Config;
use umaai_core::Data;
use umasim::game::Game;

use super::{IslandData, ReplayReport, Session, Stage, Turn, verify_recording};
use crate::game::replay::game_for_replay;
use crate::testing;

fn input() -> Result<Value> {
    let path = testing::repo_root().join("tests/fixtures/continuous/dec17.json");
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

fn verify(recording: &Value, through: u8, seed: u64) -> Result<ReplayReport> {
    let dir = testing::data_dir();
    Data::init(&dir)?;
    let mut config = Config::load_from_data_root(&dir, None)?;
    config.sim.seed = seed;
    let data = Arc::new(IslandData::load(&dir)?);
    verify_recording(&serde_json::to_vec(recording)?, through, &config, data)
}

#[test]
fn first_period_through_second_plan() -> Result<()> {
    let report = verify(&input()?, 12, 42)?;
    assert_eq!((report.plans, report.reviews, report.races), (2, 1, 1));
    assert_eq!((report.trainings, report.island_trainings), (9, 1));
    assert_eq!(report.stats, [225, 266, 240, 198, 133]);
    assert_eq!((report.skill_pt, report.hint_levels, report.fans), (329, 6, 1151));
    Ok(())
}

#[test]
fn complete_career_before_skill_purchase() -> Result<()> {
    let record = input()?;
    let report = verify(&record, 78, 42)?;
    assert_eq!((report.plans, report.reviews, report.races), (5, 5, 13));
    assert_eq!((report.trainings, report.island_trainings), (58, 12));
    assert_eq!(report.stats, [1520, 1383, 1286, 1260, 965]);
    assert_eq!((report.skill_pt, report.hint_levels, report.fans), (4144, 94, 257872));
    assert_eq!(verify(&record, 78, 10042)?, report);
    Ok(())
}

#[test]
fn missing_or_mutated_values_cannot_reset_the_running_state() -> Result<()> {
    let mut record = input()?;
    record["turns"][1]["begin"]["events"][0]["effects"]["stats"][2] = json!(11);
    let error = verify(&record, 78, 42).unwrap_err();
    let err = format!("{error:#}");
    assert!(
        err.contains("T2") && err.contains("Train") && err.contains("五维"),
        "{err}"
    );
    Ok(())
}

fn rejected(day: usize, path: &str, replacement: Value, message: &str) -> Result<()> {
    let mut record = input()?;
    let changed = record["turns"][day - 1].pointer_mut(path).expect("实录字段存在");
    assert_ne!(changed, &replacement);
    *changed = replacement;
    let error = verify(&record, 78, 42).unwrap_err();
    let err = format!("{error:#}");
    assert!(err.starts_with(&format!("T{day}:")) && err.contains(message), "{err}");
    Ok(())
}

#[test]
fn prefix_stops_after_planning_and_rejects_missing_turns() -> Result<()> {
    let mut record = input()?;
    record["turns"].as_array_mut().unwrap().truncate(12);
    assert_eq!(verify(&record, 12, 42)?.plans, 2);
    let err = verify(&record, 78, 42).unwrap_err();
    assert!(err.to_string().contains("T13"));
    rejected(12, "/review", Value::Null, "评价实录")?;
    rejected(12, "/plan", Value::Null, "建设计划")?;
    rejected(3, "/panel/plan", json!([10110, 10210, 10610]), "建设顺序")
}

#[test]
fn catches_illegal_placement_even_on_an_unselected_training() -> Result<()> {
    rejected(1, "/panel/placement/outside/2", json!([5]), "尚未出场")?;
    rejected(1, "/panel/placement/outside/2", json!([7]), "尚未出场")?;
    rejected(5, "/panel/placement/marked", json!([3]), "灵感标记")?;
    rejected(7, "/panel/placement/house/1", json!(0), "海之家成员")
}

#[test]
fn tucker_inputs_are_mandatory_at_the_correct_stage() -> Result<()> {
    rejected(8, "/unlock", Value::Null, "解锁判定")?;
    rejected(13, "/repeat", Value::Null, "重复事件判定")?;
    rejected(20, "/unlock_choice", Value::Null, "解锁选项")?;
    rejected(41, "/gain_development", json!(true), "发展 Pt")?;
    rejected(46, "/third_choice", json!(1), "五维")
}

#[test]
fn delayed_construction_and_multi_hint_selection_require_separate_receipts() -> Result<()> {
    rejected(40, "/end_hint", json!({"slot":3,"group":1}), "未消费")?;
    rejected(41, "/begin_hint", Value::Null, "缺少建设")?;
    rejected(56, "/end_hint", Value::Null, "缺少建设")?;
    rejected(56, "/training_hints", json!([]), "领取数不符")?;
    rejected(56, "/training_hints/0/slot", json!(0), "未标记")?;
    rejected(56, "/training_hints/0/group", json!(998), "灵感组")
}

#[test]
fn validates_training_receipt_before_the_end_batch() -> Result<()> {
    rejected(7, "/training/result/bonds/5", json!(42), "训练直接实结")?;
    rejected(56, "/training/points", json!(819), "训练后发展 Pt")?;
    rejected(65, "/panel/tickets", json!(2), "岛训券")?;
    rejected(71, "/training/result/stats/0", json!(1413), "训练直接实结")
}

#[test]
fn rejects_omitted_result_and_out_of_order_goal() -> Result<()> {
    rejected(5, "/end/outcome", Value::Null, "休息")?;
    rejected(12, "/end/outcome", Value::Null, "真实赛果")?;
    rejected(34, "/end/outcome/result/effects/hints", json!([]), "灵感")?;
    rejected(76, "/end/outcome/result/program_id", json!(2211), "当日目标")?;
    let ending = &input()?["turns"][77]["end"]["events"];
    assert_eq!(ending[0]["story"], 400000091);
    assert_eq!(ending[1]["story"], 501029111);
    rejected(78, "/end/events", json!([ending[1]]), "技能 Pt")?;
    rejected(78, "/end/events", json!([ending[0]]), "五维")
}

#[test]
fn checks_full_flags_aptitudes_and_skill_history() -> Result<()> {
    let flags = umaai_core::UmaFlags {
        lucky_count: 1,
        aijiao: true,
        ..Default::default()
    };
    let mut record = input()?;
    record["turns"][77]["end"]["events"][1]["effects"]["flags"] = serde_json::to_value(flags)?;
    let err = verify(&record, 78, 42).unwrap_err();
    let err = format!("{err:#}");
    assert!(err.contains("T78") && err.contains("完整状态"), "{err}");
    rejected(31, "/begin/fixed/aptitudes/distance/2", json!(7), "适性")?;
    rejected(51, "/begin/events/0/source/skill", json!(110292), "固有技能")?;
    rejected(55, "/begin/events/0/source/before", json!(1), "固有技能")
}

#[test]
fn a_failed_end_keeps_the_action_for_retry_and_cannot_pay_twice() -> Result<()> {
    let trace: super::Recording = serde_json::from_value(input()?)?;
    let mut session = Session::start(game_for_replay()?, trace.initial, 42)?;
    let mut turns = trace.turns.into_iter();
    for value in turns.by_ref().take(5) {
        session.run(serde_json::from_value(value)?)?;
    }
    let mut turn: Turn = serde_json::from_value(turns.next().unwrap())?;
    assert_eq!(turn.day, 6);
    session.game.replay_begin(&turn)?;
    session.act(&turn)?;
    session.advance(Stage::End)?;
    let game = &mut session.game;
    let pending = game.clone();
    assert!(game.note_training(&crate::game::Action::Train(0)).is_err());
    let draw = turn.end_hint.take();
    assert!(game.replay_end(&turn).is_err());
    assert!(!game.next());
    assert_eq!(game, &pending);
    turn.end_hint = draw;
    // 建设奖励及完成标记已写到副本，未消费的多余记录仍须阻止提交。
    turn.training_hints.push(draw.unwrap());
    let error = game.replay_end(&turn).unwrap_err();
    assert!(error.to_string().contains("未消费"));
    assert_eq!(game, &pending);
    turn.training_hints.clear();
    game.replay_end(&turn)?;
    let paid = game.clone();
    assert_eq!(game.progress()?.view().tickets, 1);
    assert!(game.replay_end(&turn).is_err());
    game.run_event_stage(turn.day)?;
    assert_eq!(game, &paid);
    assert!(game.next());
    assert_eq!(game.day()?, 7);
    session.run(serde_json::from_value(turns.next().unwrap())?)?;
    Ok(())
}
