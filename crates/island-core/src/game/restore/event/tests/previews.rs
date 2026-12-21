use super::*;
use umaai_core::gamedata::ExtraStatus;

#[test]
fn fixed_losses_use_the_correct_axis_and_respect_mood_and_vital_limits() -> Result<()> {
    let mut game = train(8)?;
    game.restore_conditions(&[], &mut Vec::new())?;
    game.uma.five_status = [100; 5];
    game.uma.motivation = 2;
    game.uma.vital = 6;
    game.uma.skill_pt = 50;
    let effects = [(13, 5, 0), (2, 4, 9), (2, 10, 15), (1, 11, 4), (2, 20, 2), (2, 30, 7)];
    let rows = card_event()?.preview(&game, &[reward_row(1, &effects)?], 1)?;
    let gains = rows[0].preview(&game)?.1;
    assert!(gains.contains(&EventGain::StatusPt([5, 5, 5, -4, 5, -7])));
    assert!(gains.contains(&EventGain::Vital(-15, -6)));
    assert!(gains.contains(&EventGain::Motivation(-2, -1)));
    let next = Effect::branch(&game, &rows, 99)?;
    assert_eq!(next.uma.five_status, [105, 105, 105, 96, 105]);
    assert_eq!(next.uma.max_vital, game.uma.max_vital + 4);
    assert_eq!((next.uma.vital, next.uma.motivation, next.uma.skill_pt), (0, 1, 43));
    Ok(())
}

#[test]
fn tip_ids_share_the_group_but_cap_each_rarity_separately() -> Result<()> {
    let mut game = train(1)?;
    game.add_skill_hint(20038, 1, 4)?;
    let original = game.clone();
    let rewards = [(6, 200382, 3), (6, 200382, 1), (6, 200381, 2)];
    let rows = card_event()?.preview(&game, &[reward_row(1, &rewards)?], 1)?;
    let (preview, gains) = rows[0].preview(&game)?;
    let tip = |id, rarity, levels, added| EventGain::Tip { id, rarity, levels, added };
    assert_eq!(
        gains,
        [tip(200382, 1, 3, 1), tip(200382, 1, 1, 0), tip(200381, 2, 2, 2)]
    );
    let Preview::General(event, _) = preview else {
        bail!("灵感应进入普通事件估值");
    };
    assert_eq!(event.choices[0][0].value.hint_level, 3);
    let next = Effect::branch(&game, &rows, 11)?;
    assert_eq!((next.hints.level(20038, 1), next.hints.level(20038, 2)), (5, 2));
    assert_eq!(next.uma.total_hints - game.uma.total_hints, 3);
    assert_eq!(game, original);
    Ok(())
}

#[test]
fn random_stat_gains_and_losses_draw_the_same_distinct_axes() -> Result<()> {
    let mut game = train(8)?;
    game.uma.five_status = [100; 5];
    let input = card_event()?;
    let gains = input.preview(&game, &[reward_row(1, &[(14, 3, 7)])?], 1)?;
    let losses = input.preview(&game, &[reward_row(2, &[(34, 3, 7)])?], 2)?;
    let random = |value| [EventGain::Extra(ExtraStatus::Random { count: 3, value })];
    assert_eq!(gains[0].preview(&game)?.1, random(7));
    assert_eq!(losses[0].preview(&game)?.1, random(-7));
    for seed in 0..8 {
        let up = Effect::branch(&game, &gains, seed)?.uma.five_status;
        let down = Effect::branch(&game, &losses, seed)?.uma.five_status;
        assert_eq!(up.iter().filter(|&&n| n == 107).count(), 3);
        assert_eq!(up.iter().filter(|&&n| n == 100).count(), 2);
        assert_eq!(down, up.map(|value| 200 - value));
    }
    Ok(())
}

#[test]
fn staff_and_guest_bonds_respect_the_recipient_and_deck() -> Result<()> {
    let mut game = train(8)?;
    let mut input = card_event()?;
    let slot = game.person_index_of_type(PersonType::Reporter).context("缺少记者")?;
    game.persons_mut()[slot].friendship = 97;
    let rows = input.preview(&game, &[reward_row(1, &[(4, 9003, 5)])?], 1)?;
    assert_eq!(rows[0].preview(&game)?.1, [EventGain::Friendship(5, 3)]);
    assert_eq!(Effect::branch(&game, &rows, 3)?.persons()[slot].friendship, 100);
    input.support_card_id = 30021;
    let guest = input.preview(&game, &[reward_row(1, &[(5, 9001, 5)])?], 1)?;
    assert!(guest[0].preview(&game)?.1.is_empty());
    assert_eq!(Effect::branch(&game, &guest, 3)?.persons(), game.persons());
    Ok(())
}

#[test]
fn preview_unlock_applies_only_the_listed_tucker_rewards() -> Result<()> {
    let mut game = train(8)?;
    game.restore_conditions(&[], &mut Vec::new())?;
    game.friend.out_state = FriendOutState::BeforeUnlock;
    let mut input = card_event()?;
    input.story_id = 809049004;
    input.support_card_id = 30257;
    let unlock = reward_row(1, &[(11, 9049, 0), (1, 30, 13), (9, 26, 0)])?;
    let rows = input.preview(&game, &[unlock], 1)?;
    let next = Effect::branch(&game, &rows, 41)?;
    assert_eq!(next.friend.out_state, FriendOutState::AfterUnlock);
    assert_eq!(next.uma.skill_pt - game.uma.skill_pt, 13);
    assert_eq!(next.uma.flags.lucky_count, 1);
    assert_eq!(next.uma.five_status, game.uma.five_status);
    assert_eq!(next.uma.vital, game.uma.vital);
    assert_eq!(next.persons(), game.persons());
    assert!(Effect::branch(&next, &rows, 41).is_err());
    assert!(input.preview(&game, &[reward_row(1, &[(1, 30, 13)])?], 1).is_err());
    Ok(())
}

#[test]
fn random_treatment_requires_an_unambiguous_set_of_illnesses() -> Result<()> {
    let mut game = train(8)?;
    game.restore_conditions(&[1, 6], &mut Vec::new())?;
    let input = card_event()?;
    assert!(input.preview(&game, &[reward_row(1, &[(16, 1, 0)])?], 1).is_err());
    let rows = input.preview(&game, &[reward_row(1, &[(16, 2, 0)])?], 1)?;
    let next = Effect::branch(&game, &rows, 3)?;
    assert!(next.uma.flags.ill.is_empty() && !next.uma.flags.bad_trainer);
    Ok(())
}

#[test]
fn unknown_or_invalid_rewards_cannot_become_an_empty_result() -> Result<()> {
    let game = train(8)?;
    let input = card_event()?;
    for invalid in [
        (99, 0, 0),
        (1, 99, 1),
        (1, 1, -1),
        (2, 1, 10001),
        (4, 0, 5),
        (5, 0, 5),
        (6, 0, 1),
        (6, 200382, 0),
        (6, 200382, 6),
        (9, 9999, 0),
        (11, 9049, 0),
        (13, 0, 0),
        (14, 6, 3),
        (34, 0, 3),
        (19, 5, 0),
        (45, -1, 0),
    ] {
        assert!(
            input.preview(&game, &[reward_row(1, &[invalid])?], 1).is_err(),
            "{invalid:?}"
        );
    }
    for invalid in [
        vec![],
        vec![(9, 6, 0), (9, 10, 0)],
        vec![(4, 9002, 5), (4, 9003, 5)],
        vec![(14, 1, 2), (34, 1, 2)],
    ] {
        assert!(input.preview(&game, &[reward_row(1, &invalid)?], 1).is_err());
    }
    for (prob, extra) in [(0, 0), (1, 1)] {
        let row = serde_json::from_value(json!({"select_index": 1, "prob": prob, "gain_param_array": [
            {"display_id": 1, "effect_value_0": 1, "effect_value_1": 5, "effect_value_2": extra}
        ]}))?;
        assert!(input.preview(&game, &[row], 1).is_err());
    }
    Ok(())
}
