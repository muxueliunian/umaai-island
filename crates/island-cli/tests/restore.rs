//! 针对 v1 稳定行动日和评价后规划日检查还原后的实际推演根。

use anyhow::{Context, Result};
use island_core::game::restore::{OnlineFrame, OnlineRoot, PlanningInput};
use island_core::{Action, IslandConfig, IslandData, Stage, testing};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::{Value, json};
use umaai::Config;
use umaai_core::{Data, Ill};
use umasim::game::Game;
use umasim::search::FlatSearchGame;

fn restore(mut request: Value) -> Result<OnlineRoot> {
    let dir = testing::data_dir();
    Data::init(&dir)?;
    let config = Config::load_from_data_root(&dir, None)?;
    let policy = IslandConfig::load(dir.join("island_config.toml"), None)?;
    let fields = request.as_object_mut().context("缺少输入对象")?;
    let planning: Option<PlanningInput> = fields.remove("planning").map(serde_json::from_value).transpose()?;
    for key in ["id", "cmd", "search", "correlation", "observed_panels"] {
        fields.remove(key);
    }
    let frame: OnlineFrame = serde_json::from_value(request)?;
    Ok(frame.restore(planning.as_ref(), &config, &policy, IslandData::load(dir)?.into(), 17)?)
}

#[test]
fn after_review_plan_preserves_history_and_does_not_pay_twice() -> Result<()> {
    let mut request: Value = serde_json::from_str(include_str!("bridge_plan_t24.json"))?;
    request["state"]["skill_pt_spent"] = json!(100);
    request["state"]["skill_score"] = json!(240);
    request["state"]["five_status"][0] = json!(1301);
    request["state"]["chara_effects"] = json!([1, 3, 6, 7, 8, 9, 26]);
    request["home_constraints"]["race_history"][0]["fans_gained"] = Value::Null;
    let root = restore(request)?;
    let mut game = root.game().clone();
    assert_eq!(game.stage(), Stage::Plan.into());
    assert_eq!(game.turn(), 23);
    assert_eq!(game.uma().five_status[0], 1402);
    assert_eq!(game.uma().five_status_limit[0], 2600);
    assert_eq!(game.uma().skill_pt, 720);
    assert_eq!(game.uma().skill_score, 240);
    assert_eq!(game.view().great_reviews, 2);
    assert_eq!(game.view().fans, Some(6389));
    assert_eq!(game.train_level_count, [5, 1, 0, 2, 10]);
    assert_eq!(game.train_level(0), 3);
    assert_eq!(game.persons().len(), 17);
    assert_eq!(game.persons()[6].friendship, 32);
    assert_eq!(game.persons()[7].friendship, 27);
    assert_eq!(game.hints().level(20141, 1), 2);
    assert_eq!(
        game.uma().flags.ill.bits(),
        Ill::NIGHT.bits() | Ill::SKIN.bits() | Ill::BAD_TRAINER.bits()
    );
    assert!(game.uma().flags.aijiao && game.uma().flags.qiezhe && game.uma().flags.bad_trainer);
    let history = game.online_history().context("缺少原始历史")?;
    assert_eq!(history.chara_effects, [1, 3, 6, 7, 8, 9, 26]);
    assert_eq!(history.skill_pt_spent, 100);
    assert_eq!(history.tucker_events[4].choice, Some(2));
    assert_eq!(history.race_history[0].fans_gained, None);
    let before = game.uma().clone();
    let action = game.list_actions()?.into_iter().next().context("缺少计划")?;
    assert!(matches!(action, Action::Plan(_)));
    game.apply_root_action(&action, &mut StdRng::seed_from_u64(1))?;
    assert!(game.next());
    assert_eq!(game.stage(), Stage::Begin.into());
    assert_eq!(game.turn(), 24);
    assert_eq!(game.uma(), &before);
    assert_eq!(game.view().construction.context("缺少建设")?.tickets, 0);
    Ok(())
}

#[test]
fn practice_and_creek_effects_stack_in_both_previews_and_rollouts() -> Result<()> {
    // T29 实帧的低体力变体，避开 0% 下限，逐项检查负偏移。岛训练仍为 0%。
    let mut request: Value = serde_json::from_str(include_str!("bridge_t29.json"))?;
    request["state"]["vital"] = json!(24);
    request["home_constraints"]["enabled_commands"]
        .as_array_mut()
        .context("缺少指令")?
        .push(json!(801));
    request["home_constraints"]["disabled_commands"] = json!([]);
    for (practice, regular) in [(0, 0), (6, 2), (10, -2), (11, -5)] {
        for (creek, extra) in [(0, 0), (12, 2), (13, -2)] {
            let ids: Vec<_> = [creek, practice].into_iter().filter(|&id| id != 0).collect();
            request["state"]["chara_effects"] = json!(ids);
            for (slot, base) in [54, 52, 55, 57, 16].into_iter().enumerate() {
                request["observed_panels"][slot]["failure_rate"] = json!(base + regular + extra);
            }
            let root = restore(request.clone())?;
            assert!(!root.warnings.iter().any(|w| w.contains("角色状态")));
            let panels = serde_json::from_value::<Vec<_>>(request["observed_panels"].clone())?;
            let diff = root.verify_panels(&panels)?;
            assert!(diff.is_empty(), "{ids:?}: {diff:?}");
            let game = root.game().fork_for_rollout(37);
            assert_eq!(game.uma().flags.good_trainer, matches!(practice, 10 | 11));
            assert_eq!(game.uma().flags.bad_trainer, practice == 6);
            assert_eq!(game.list_actions()?.contains(&Action::Clinic), practice == 6);
            assert_eq!(
                game.training_preview(&Action::Train(4))?.failure_rate,
                (16 + regular + extra) as u8
            );
            assert_eq!(game.training_preview(&Action::IslandTrain)?.failure_rate, 0);
        }
    }
    for ids in [[6, 10], [11, 6], [10, 11], [12, 13]] {
        request["state"]["chara_effects"] = json!(ids);
        assert!(restore(request.clone()).is_err(), "{ids:?}");
    }
    Ok(())
}

#[test]
fn tucker_rank_and_actual_level_are_independent_and_panels_are_read_only() -> Result<()> {
    let mut request: Value = serde_json::from_str(include_str!("bridge_t1.json"))?;
    let panels = serde_json::from_value::<Vec<_>>(request["observed_panels"].clone())?;
    let root = restore(request.clone())?;
    let before = root.game().clone();
    assert!(root.verify_panels(&panels)?.is_empty());
    assert_eq!(root.game(), &before);
    for (card, level, recovery, event, budget) in [(302574, 30, 40, 20, 400), (101284, 20, 20, 10, 300)] {
        request["deck"]["cards"][5] = json!(card);
        request["deck"]["card_levels"][5] = json!(level);
        request["construction"]["planning_cost"] = json!(budget);
        request["construction"]["gain_shima_training_pt_array"] = json!([budget / 200 * 100, budget]);
        let root = restore(request.clone())?;
        let game = root.game();
        assert_eq!(game.friend.vital_bonus, recovery);
        assert_eq!(game.friend.event_bonus, event);
        assert_eq!(game.friend.card_id, Some(card / 10));
        assert_eq!(game.view().construction.context("缺少建设")?.budget, budget);
    }
    Ok(())
}
