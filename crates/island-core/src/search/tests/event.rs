use serde_json::json;
use umaai_core::gamedata::ActionValue;

use super::*;
use crate::game::restore::EventInput;

// 前两个按钮的实收相同。第一个需要加权抽签，其中一个结果再无放回抽五项属性。
// 第三个按钮的技能 Pt 不同，用来验证 RACE 按实际按钮顺序归约了各自的样本。
fn event_input(timing: u32) -> Result<EventInput> {
    let all = json!({"display_id": 13, "effect_value_0": 2, "effect_value_1": 0, "effect_value_2": 0});
    let random = json!({"display_id": 14, "effect_value_0": 5, "effect_value_1": 2, "effect_value_2": 0});
    let pt = |amount| json!({"display_id": 1, "effect_value_0": 30, "effect_value_1": amount, "effect_value_2": 0});
    Ok(serde_json::from_value(json!({
        "event_id": 3010, "story_id": 900001777, "play_timing": timing, "support_card_id": 0,
        "choice_numbers": [2, 1, 3], "remaining_events": 0, "choice_reward_array": [
            {"select_index": 1, "gain_param_array": [all, pt(20)]},
            {"select_index": 2, "prob": 3, "gain_param_array": [random, pt(20)]},
            {"select_index": 3, "gain_param_array": [all, pt(5)]},
            {"select_index": 2, "prob": 1, "gain_param_array": [all, pt(20)]}
        ]
    }))?)
}

fn check_rollouts(game: IslandGame, timing: u32, stages: &[Stage]) -> Result<()> {
    let event = event_input(timing)?;
    let root = EventRoot::for_test(game.clone(), &event)?;
    assert!(root.searchable());
    let mut config = IslandConfig::default();
    config.search.search_n = 2;
    config.search.pt_favor_rate = Some(1.5);
    let trainer = IslandSearchTrainer::new(config)?;
    let mut search_rng = StdRng::seed_from_u64(619);
    let mut manual_rng = search_rng.clone();
    let seeds = RolloutSeeds::from_rng(&mut manual_rng);
    let out = trainer.search_event(&root, &mut search_rng)?;
    assert_eq!(search_rng, manual_rng);
    assert_eq!(root.game(), &game);
    assert_eq!(out.actions, [0, 1, 2]);
    assert_eq!(out.terminal_results[0], out.terminal_results[1]);
    assert_ne!(out.terminal_results[1].pt.mean(), out.terminal_results[2].pt.mean());

    for (index, pt) in [20, 20, 5].into_iter().enumerate() {
        // 从同一已揭示局面独立创建分支，直接应用确定奖励，逐阶段推进到次日。
        let fixed = EventData {
            id: event.story_id,
            choices: vec![vec![EventChoice {
                value: ActionValue {
                    status_pt: [2, 2, 2, 2, 2, pt],
                    ..Default::default()
                },
                ..Default::default()
            }]],
            ..Default::default()
        };
        let mut stats = IslandTerminalStats::default();
        let mut total = 0.0;
        for slot in 0..2 {
            let seed = seeds.seed_at(slot);
            let mut decision = StdRng::seed_from_u64(seed);
            let mut expected = game.fork_for_rollout(seed);
            expected.apply_event(&fixed, 0, &mut decision)?;
            let mut applied = root.branch(index, seed)?;
            assert_eq!(applied.uma(), expected.uma());
            assert_eq!(applied.events.get(&event.story_id), Some(&1));
            assert_eq!(
                applied.take_rule_streams()?.event,
                expected.clone().take_rule_streams()?.event
            );
            let hand = IslandTrainer::default();
            for &stage in stages {
                if stage != Stage::Train {
                    assert!(expected.next());
                }
                assert_eq!((expected.turn(), expected.stage()), (game.turn(), stage.into()));
                expected.run_stage(&hand, &mut decision)?;
            }
            assert!(expected.next());
            assert_eq!(
                (expected.turn(), expected.stage()),
                (game.turn() + 1, Stage::Begin.into())
            );
            expected.run_full_game(&hand, &mut decision)?;
            assert_eq!(expected.turn(), crate::MAX_TURN);
            IslandTerminal::of(&expected).accumulate_into(&mut stats);
            total += expected.search_score(1.5)?;
        }
        assert_eq!(out.action_results[index].count(), 2);
        assert_eq!(out.action_results[index].mean(), total / 2.0);
        assert_eq!(out.terminal_results[index], stats);
    }
    Ok(())
}

#[test]
fn search_event_before_action_runs_train_and_end_with_paired_scenarios() -> Result<()> {
    check_rollouts(root(8, Stage::Train)?, 1, &[Stage::Train, Stage::End])
}

#[test]
fn search_event_after_action_continues_with_checkpoint_review_and_plan() -> Result<()> {
    let mut game = root(24, Stage::End)?;
    game.run_stage(&IslandTrainer::default(), &mut StdRng::seed_from_u64(15))?;
    check_rollouts(game, 6, &[Stage::CheckPoint, Stage::Review, Stage::Plan])
}
