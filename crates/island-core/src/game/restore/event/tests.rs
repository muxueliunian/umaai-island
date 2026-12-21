mod inputs;
mod local;
mod previews;

use anyhow::Context;
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::json;
use umaai::protocol::{StoryChoice, StoryEffectValue};
use umaai_core::Ill;
use umaai_core::gamedata::ActionValue;
use umasim::game::{FriendOutState, Game, PersonType};

use super::*;
use crate::game::{Action, HomeCommands, TurnOutcome, test_game};
use crate::{IslandTrainer, Stage};

fn train(day: u8) -> Result<IslandGame> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(51);
    while game.day()? != day || game.stage != Stage::Train {
        game.run_stage(&IslandTrainer::default(), &mut rng)?;
        assert!(game.next());
    }
    Ok(game)
}

fn action_taken(game: &mut IslandGame) -> Result<()> {
    game.record_action(game.day()?, 0, false)?;
    game.stage = Stage::End;
    game.outcome = TurnOutcome::Settled;
    Ok(())
}

fn reward_row(number: u32, effects: &[(u32, i32, i32)]) -> Result<RewardRow> {
    weighted_row(number, effects, None)
}

fn weighted_row(number: u32, effects: &[(u32, i32, i32)], prob: Option<u32>) -> Result<RewardRow> {
    let params: Vec<_> = effects
        .iter()
        .map(|&(id, key, amount)| {
            json!({"display_id": id, "effect_value_0": key, "effect_value_1": amount, "effect_value_2": 0})
        })
        .collect();
    Ok(serde_json::from_value(
        json!({"select_index": number, "gain_param_array": params, "prob": prob}),
    )?)
}

fn ura_choice(text: &str, values: [i32; 10], names: &[&str]) -> StoryChoice {
    StoryChoice {
        success_effect: text.into(),
        success_effect_value: Some(StoryEffectValue {
            values: values.to_vec(),
            skill_names: names.iter().map(|&s| s.to_owned()).collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn card_event() -> Result<EventInput> {
    Ok(serde_json::from_value(json!({
        "event_id": 3001, "story_id": 830263002, "play_timing": 1, "support_card_id": 30263,
        "remaining_events": 0, "choice_numbers": [1, 2]
    }))?)
}

#[test]
fn extra_training_uses_the_actual_command_and_does_not_repeat_training() -> Result<()> {
    let mut game = train(8)?;
    action_taken(&mut game)?;
    game.uma.vital = 50;
    game.uma.flags.aijiao = true;
    let slot = game.person_index_of_type(PersonType::Yayoi).context("缺少理事长")?;
    game.persons_mut()[slot].friendship = 70;
    let input: EventInput = serde_json::from_value(json!({
        "event_id": 7017, "story_id": 501029715, "play_timing": 6, "last_command_id": 102,
        "support_card_id": 0, "remaining_events": 0, "choice_numbers": [2, 1]
    }))?;
    let choices = input.effects(&game, None, &mut Vec::new())?;
    let mut extra = Effect::branch(&game, &choices[1], 37)?;
    assert_eq!(extra.uma.vital, 45);
    assert_eq!(extra.persons()[slot].friendship, 75);
    let mut expected = game.uma.five_status;
    expected[2] += 5;
    assert_eq!(extra.uma.five_status, expected);
    assert_eq!(extra.train_level_count, game.train_level_count);
    assert!(extra.next());
    assert_eq!((extra.day()?, extra.stage), (9, Stage::Begin));
    assert_eq!(Effect::branch(&game, &choices[0], 37)?.uma.vital, 55);
    assert_eq!(game.uma.vital, 50);
    Ok(())
}

#[test]
fn outing_bonus_precedes_review_and_new_year_precedes_action() -> Result<()> {
    let mut game = train(24)?;
    action_taken(&mut game)?;
    game.friend.out_state = FriendOutState::AfterUnlock;
    game.friend.out_used.fill(false);
    game.friend.out_used[0] = true;
    let mut next = Effect::branch(&game, &[Effect::tucker(400011111, 1)], 43)?;
    assert_eq!(next.friend.out_used, game.friend.out_used);
    assert_eq!(next.eval_state().points, game.eval_state().points + 80);
    assert_eq!(next.uma.skill_pt, game.uma.skill_pt + 3);
    let mut rng = StdRng::seed_from_u64(12);
    for stage in [Stage::CheckPoint, Stage::Review, Stage::Plan, Stage::Begin] {
        assert!(next.next());
        assert_eq!(next.stage, stage);
        next.run_stage(&IslandTrainer::default(), &mut rng)?;
    }
    assert!(next.next());
    assert_eq!((next.day()?, next.stage), (25, Stage::Train));
    let input: EventInput = serde_json::from_value(json!({
        "event_id": 3001, "story_id": 501029101, "play_timing": 1, "support_card_id": 0,
        "remaining_events": 0, "choice_numbers": [1, 2], "choice_reward_array": [
            {"select_index": 2, "gain_param_array": [
                {"display_id": 1, "effect_value_0": 10, "effect_value_1": 20, "effect_value_2": 0}
            ]},
            {"select_index": 1, "gain_param_array": [
                {"display_id": 1, "effect_value_0": 4, "effect_value_1": 25, "effect_value_2": 0}
            ]}
        ]
    }))?;
    let choices = input.effects(&next, None, &mut Vec::new())?;
    next.uma.vital = next.uma.max_vital - 2;
    assert_eq!(choices[1][0].preview(&next)?.1, [EventGain::Vital(20, 2)]);
    let new_year = Effect::branch(&next, &choices[0], 77)?;
    assert_eq!(new_year.uma.five_status[3], next.uma.five_status[3] + 25);
    assert_eq!((new_year.day()?, new_year.stage), (25, Stage::Train));
    assert_eq!(new_year.list_actions()?, next.list_actions()?);
    assert_eq!(new_year.uma.five_status[0], next.uma.five_status[0]);
    // 从本人新年尚待选择的真实时点继续，塔克固定事件还没有发过。
    next.events.remove(&809049021);
    let pending = Effect::branch(&next, &choices[0], 77)?;
    assert_eq!(pending.uma.five_status[0], next.uma.five_status[0] + 13);
    assert_eq!(pending.uma.vital, next.uma.max_vital);
    assert_eq!(pending.events.get(&809049021), Some(&1));
    Ok(())
}

#[test]
fn taiwan_bond_includes_charm_exactly_once() -> Result<()> {
    let mut game = train(8)?;
    game.uma.flags.aijiao = true;
    let slot = game.person_index_of_card(30263).context("缺少测试支援卡")?;
    let mut gain = rewards::Gain::default();
    gain.observed_bond(&game, slot, 7)?;
    let choices = [Effect::general(830263002, gain)];
    for (before, after) in [(75, 82), (100, 100)] {
        game.persons_mut()[slot].friendship = before;
        assert_eq!(choices[0].preview(&game)?.1, [EventGain::Friendship(7, after - before)]);
        assert_eq!(Effect::branch(&game, &choices, 37)?.persons()[slot].friendship, after);
    }
    Ok(())
}

#[test]
fn charm_and_bond_in_the_same_event_use_the_previous_flags() -> Result<()> {
    let mut game = train(8)?;
    game.uma.flags.aijiao = false;
    let slot = game.person_index_of_card(30263).context("缺少测试支援卡")?;
    game.persons_mut()[slot].friendship = 70;
    let bond = (4, i32::try_from(game.deck[slot].data.chara_id)?, 5);
    let charm = (9, 8, 0);
    let mut input = card_event()?;
    input.choice_reward_array = Some(vec![reward_row(1, &[charm, bond])?, reward_row(2, &[bond, charm])?]);
    for rows in input.effects(&game, None, &mut Vec::new())? {
        let (preview, changes) = rows[0].preview(&game)?;
        assert!(matches!(
            changes.as_slice(),
            [EventGain::Friendship(5, 5), EventGain::Added(flags)] if flags.aijiao
        ));
        let Preview::General(event, _) = preview else {
            anyhow::bail!("应按普通事件估值");
        };
        assert_eq!(event.choices[0][0].value.friendship, 5);
        let after = Effect::branch(&game, &rows, 37)?;
        assert!(after.uma.flags.aijiao);
        assert_eq!(after.persons()[slot].friendship, 75);
        assert_eq!(after.deck[slot].friendship, 75);
    }
    game.uma.flags.aijiao = true;
    let loss = ActionValue {
        friendship: -5,
        ..Default::default()
    };
    let loss = rewards::Gain::from_value(loss, Some(slot), &[])?;
    let rows = [Effect::general(input.story_id, loss)];
    assert_eq!(rows[0].preview(&game)?.1, [EventGain::Friendship(-5, -5)]);
    assert_eq!(Effect::branch(&game, &rows, 37)?.persons()[slot].friendship, 65);
    Ok(())
}

#[test]
fn good_trainer_replaces_both_bad_trainer_flags_and_keeps_other_illness() -> Result<()> {
    let mut game = train(8)?;
    let input = card_event()?;
    let row = reward_row(1, &[(9, 10, 0)])?;
    for (conditions, expected) in [(&[6][..], Ill::NONE), (&[6, 1][..], Ill::NIGHT)] {
        game.restore_conditions(conditions, &mut Vec::new())?;
        assert_eq!(game.trainer_bias(), 2);
        let effects = input.preview(&game, std::slice::from_ref(&row), 1)?;
        let Preview::General(event, _) = effects[0].preview(&game)?.0 else {
            anyhow::bail!("应按普通事件估值");
        };
        let after = Effect::branch(&game, &effects, 19)?;
        assert_eq!(game.event_flags(&event.choices[0][0]), after.uma.flags);
        assert!(after.uma.flags.good_trainer && !after.uma.flags.bad_trainer);
        assert_eq!(after.uma.flags.ill, expected);
        assert_eq!(after.trainer_bias(), -2);
    }
    Ok(())
}

#[test]
fn preview_records_each_condition_and_counts_repeated_rewards() -> Result<()> {
    let game = train(8)?;
    let input = card_event()?;
    let effects = [7, 8, 10, 25, 25, 26, 32, 32].map(|id| (9, id, 0));
    let rows = input.preview(&game, &[reward_row(1, &effects)?], 1)?;
    let gains = rows[0].preview(&game)?.1;
    let [EventGain::Added(flags)] = gains.as_slice() else {
        bail!("缺少新增状态");
    };
    assert!(flags.qiezhe && flags.aijiao && flags.good_trainer);
    assert_eq!(
        (flags.positive_thinking_count, flags.lucky_count, flags.refresh_mind),
        (2, 1, 2)
    );
    Ok(())
}

#[test]
fn preview_lists_illnesses_once_for_both_gain_and_treatment() -> Result<()> {
    let mut game = train(8)?;
    game.restore_conditions(&[], &mut Vec::new())?;
    let input = card_event()?;
    let diseases = [1, 2, 3, 4, 5, 6].map(|id| (9, id, 0));
    let rows = input.preview(&game, &[reward_row(1, &diseases)?], 1)?;
    let gains = rows[0].preview(&game)?.1;
    let [EventGain::Added(flags)] = gains.as_slice() else {
        bail!("缺少新增疾病");
    };
    assert_eq!(flags.ill, Ill::ALL_KINDS);
    let sick = Effect::branch(&game, &rows, 23)?;
    let cure = input.preview(&sick, &[reward_row(1, &[(15, 0, 0)])?], 1)?;
    assert_eq!(cure[0].preview(&sick)?.1, [EventGain::Removed(flags.clone())]);
    let healthy = Effect::branch(&sick, &cure, 23)?;
    assert!(healthy.uma.flags.ill.is_empty() && !healthy.uma.flags.bad_trainer);
    Ok(())
}

#[test]
fn ura_never_drops_unquantified_success_failure_or_sibling_results() -> Result<()> {
    let game = train(8)?;
    let input = card_event()?;
    let known = StoryChoice {
        success_effect_value: Some(StoryEffectValue {
            values: vec![5, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut story = StoryStatus {
        id: input.story_id,
        choices: vec![vec![known.clone()], vec![known.clone()]],
        ..Default::default()
    };
    let parse = |story: &StoryStatus| input.effects(&game, Some(story), &mut Vec::new());
    assert_eq!(parse(&story)?[0].len(), 1);
    story.choices[0][0].failed_effect = "未知失败效果".into();
    assert!(parse(&story).is_err());
    story.choices[0][0] = StoryChoice {
        failed_effect_value: known.success_effect_value.clone(),
        success_effect: "未知成功效果".into(),
        ..Default::default()
    };
    assert!(parse(&story).is_err());
    story.choices[0] = vec![known, StoryChoice::default()];
    assert!(parse(&story).is_err());
    Ok(())
}

#[test]
fn third_outing_checks_the_preview_and_keeps_the_next_day_specialty() -> Result<()> {
    let mut game = train(8)?;
    action_taken(&mut game)?;
    game.friend.out_state = FriendOutState::AfterUnlock;
    game.friend.out_used.fill(false);
    game.friend.out_used[..2].fill(true);
    game.tucker = Default::default();
    game.uma.flags.aijiao = true;
    game.uma.vital = 10;
    let mut input: EventInput = serde_json::from_value(json!({
        "event_id": 3001, "story_id": 809049013, "play_timing": 6, "support_card_id": 30257,
        "remaining_events": 0, "choice_numbers": [2, 1]
    }))?;
    let groups = |event: &EventInput| {
        event.groups(
            &game,
            EventSource {
                story: None,
                after_action: true,
            },
            &mut Vec::new(),
        )
    };
    let (first, _) = groups(&input)?;
    let recover = reward_row(1, &[(1, 10, 80)])?;
    let stats = reward_row(2, &[(13, 10, 0), (1, 30, 13), (1, 20, 1), (4, 9049, 7), (46, 30, 0)])?;
    input.choice_reward_array = Some(vec![recover.clone(), stats.clone()]);
    let (choices, searchable) = groups(&input)?;
    assert!(searchable);
    for (i, rows) in choices.iter().enumerate() {
        assert!(matches!(rows[0].preview(&game)?.0, Preview::Tucker(_)));
        let mut next = Effect::branch(&game, rows, 47)?;
        assert_eq!(next, Effect::branch(&game, &first[i], 47)?);
        assert_eq!(next.uma.vital, if i == 0 { 10 } else { 90 });
        assert_eq!(next.uma.skill_pt - game.uma.skill_pt, if i == 0 { 16 } else { 3 });
        assert!(next.friend.out_used[2]);
        next.begin_tucker(9, &mut StdRng::seed_from_u64(7))?;
        assert_eq!(next.tucker_specialty_bp(0), 13_000);
    }
    for incomplete in [vec![recover.clone()], vec![recover.clone(), recover.clone(), stats]] {
        input.choice_reward_array = Some(incomplete);
        assert!(groups(&input).is_err());
    }
    for bad in [(1, 30, 16), (46, 20, 0), (4, 9049, 5), (1, 10, 80)] {
        input.choice_reward_array = Some(vec![recover.clone(), reward_row(2, &[bad])?]);
        assert!(groups(&input).is_err());
    }
    Ok(())
}

#[test]
fn hidden_buttons_keep_their_story_numbers_and_skip_only_hidden_rows() -> Result<()> {
    let game = train(8)?;
    let mut input = card_event()?;
    input.choice_numbers = vec![3, 1];
    let choice = |name: &str, pt| StoryChoice {
        option: name.to_owned(),
        success_effect_value: Some(StoryEffectValue {
            values: vec![0, 0, 0, 0, 0, pt, 0, 0, 0, 0],
            ..Default::default()
        }),
        ..Default::default()
    };
    let story = StoryStatus {
        id: input.story_id,
        choices: vec![
            vec![choice("上", 1)],
            vec![StoryChoice::default()],
            vec![choice("下", 3)],
        ],
        ..Default::default()
    };
    assert_eq!(
        input.buttons(Some(&story)).collect::<Vec<_>>(),
        [(3, Some("下")), (1, Some("上"))]
    );
    let groups = input.effects(&game, Some(&story), &mut Vec::new())?;
    for (group, pt) in groups.iter().zip([3, 1]) {
        assert_eq!(Effect::branch(&game, group, 21)?.uma.skill_pt, game.uma.skill_pt + pt);
    }
    input.choice_numbers[0] = 4;
    assert!(input.effects(&game, Some(&story), &mut Vec::new()).is_err());
    Ok(())
}

#[test]
fn an_event_enables_only_the_newly_available_home_command() -> Result<()> {
    let mut game = train(8)?;
    game.restore_conditions(&[], &mut Vec::new())?;
    game.friend.out_state = FriendOutState::BeforeUnlock;
    game.friend.out_used.fill(false);
    game.set_home_commands(8, HomeCommands::new(&[101, 105], &[105, 390, 801], None))?;
    let unlocked = Effect::branch(&game, &[Effect::tucker(809049004, 1)], 29)?;
    assert_eq!(unlocked.list_actions()?, [Action::Train(0), Action::TuckerOuting]);
    let input = card_event()?;
    let illness = input.preview(&game, &[reward_row(1, &[(9, 1, 0)])?], 1)?;
    let sick = Effect::branch(&game, &illness, 29)?;
    assert_eq!(sick.list_actions()?, [Action::Train(0), Action::Clinic]);
    assert_eq!(game.list_actions()?, [Action::Train(0)]);
    game.uma.flags.lucky_count = 1;
    let protected = Effect::branch(&game, &illness, 29)?;
    assert_eq!(protected.list_actions()?, [Action::Train(0)]);
    Ok(())
}

#[test]
fn island_extra_training_draws_one_axis_for_both_gain_and_loss() -> Result<()> {
    let mut game = train(8)?;
    action_taken(&mut game)?;
    game.restore_conditions(&[], &mut Vec::new())?;
    game.uma.five_status = [100; 5];
    let input: EventInput = serde_json::from_value(json!({
        "event_id": 7017, "story_id": 501029715, "play_timing": 6, "last_command_id": 3101,
        "support_card_id": 0, "remaining_events": 0, "choice_numbers": [1, 2]
    }))?;
    let fallback = input.effects(&game, None, &mut Vec::new())?;
    let expected = Effect::branch(&game, &fallback[0], 71)?.uma.five_status;
    assert_eq!(expected.iter().filter(|&&x| x == 105).count(), 1);
    for (display, sign) in [(19, 1), (20, -1)] {
        let rows = input.preview(&game, &[reward_row(1, &[(display, 5, 0)])?], 1)?;
        let after = Effect::branch(&game, &rows, 71)?;
        assert_eq!(after.uma.five_status, expected.map(|x| 100 + sign * (x - 100)));
    }
    Ok(())
}

#[test]
fn development_adds_up_without_spending_an_action_and_checks_the_window() -> Result<()> {
    let mut game = train(8)?;
    let input = card_event()?;
    let rows = input.preview(&game, &[reward_row(1, &[(45, 20, 0), (45, 30, 0)])?], 1)?;
    let (preview, gains) = rows[0].preview(&game)?;
    assert_eq!(gains, [EventGain::Development(50)]);
    assert!(matches!(preview, Preview::General(_, credits) if credits.development == 50 && credits.skill_score == 0));
    let before = game.eval_state();
    let mut next = Effect::branch(&game, &rows, 37)?;
    assert_eq!(next.eval_state().points, before.points + 50);
    assert_eq!(next.eval_state().settled, before.settled);
    assert_eq!(next.eval_state().tickets, before.tickets);
    next.record_action(8, 7, false)?;
    assert_eq!(next.eval_state().points, before.points + 57);
    action_taken(&mut game)?;
    assert_eq!(
        Effect::branch(&game, &rows, 37)?.eval_state().points,
        before.points + 50
    );
    let overflow = reward_row(1, &[(45, 65535, 0), (45, 1, 0)])?;
    assert!(input.preview(&game, &[overflow], 1).is_err());
    let early = train(1)?;
    assert!(rows[0].preview(&early).is_err());
    assert!(Effect::branch(&early, &rows, 37).is_err());
    Ok(())
}

#[test]
fn observed_friend_rewards_use_the_original_story_without_scaling_again() -> Result<()> {
    let mut game = train(8)?;
    let input = card_event()?;
    game.uma.vital = 10;
    game.friend_event_ids.insert(input.story_id);
    game.friend.vital_bonus = 60;
    game.friend.event_bonus = 30;
    let rows = input.preview(&game, &[reward_row(1, &[(1, 10, 16), (1, 30, 13)])?], 1)?;
    assert!(!rows[0].preview_game(&game).friend_event_ids.contains(&input.story_id));
    let after = Effect::branch(&game, &rows, 37)?;
    assert_eq!(after.uma.vital, 26);
    assert_eq!(after.uma.skill_pt, game.uma.skill_pt + 13);
    assert_eq!(after.events.get(&input.story_id), Some(&1));
    assert_eq!(after.friend_event_ids, game.friend_event_ids);
    let raw = ActionValue {
        vital: 10,
        status_pt: [0, 0, 0, 0, 0, 10],
        ..Default::default()
    };
    let raw = rewards::Gain::from_value(raw, None, &[])?;
    let fallback = [Effect::general(input.story_id, raw)];
    assert!(
        fallback[0]
            .preview_game(&game)
            .friend_event_ids
            .contains(&input.story_id)
    );
    assert_eq!(Effect::branch(&game, &fallback, 37)?, after);
    Ok(())
}

#[test]
fn weighted_results_and_random_stats_leave_the_same_turn_event_stream_aligned() -> Result<()> {
    let mut game = train(12)?;
    action_taken(&mut game)?;
    let mut input = card_event()?;
    let random = |count| {
        json!({"select_index": 1, "prob": 1, "gain_param_array": [
            {"display_id": 14, "effect_value_0": count, "effect_value_1": 5, "effect_value_2": 0}
        ]})
    };
    input.choice_reward_array = Some(vec![
        serde_json::from_value(random(1))?,
        serde_json::from_value(random(2))?,
        reward_row(2, &[(1, 30, 5)])?,
    ]);
    let groups = input.effects(&game, None, &mut Vec::new())?;
    assert_eq!(groups[0].len(), 2);
    for seed in 1..=8 {
        let mut weighted = Effect::branch(&game, &groups[0], seed)?;
        let mut single = Effect::branch(&game, &groups[1], seed)?;
        assert_eq!(weighted.take_rule_streams()?.event, single.take_rule_streams()?.event);
    }
    Ok(())
}
