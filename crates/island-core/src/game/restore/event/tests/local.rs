use super::*;

fn event(id: u32, story: u32, buttons: &[u32]) -> Result<EventInput> {
    Ok(serde_json::from_value(json!({
        "event_id": id, "story_id": story, "play_timing": 1, "support_card_id": 0,
        "remaining_events": 0, "choice_numbers": buttons
    }))?)
}

fn needle() -> Result<EventInput> {
    event(7020, 501029720, &[1, 2, 3, 4, 5])
}

#[test]
fn guide_follows_button_numbers_and_the_trainee_and_support_links() -> Result<()> {
    let mut game = train(65)?;
    let mut input = event(211036, 400011023, &[6, 2, 5, 1, 4, 3])?;
    input.play_timing = 6;
    assert!(input.effects(&game, None, &mut Vec::new()).is_err());
    action_taken(&mut game)?;
    let rows = [203112, 202662, 202452, 203222, 201611, 200461];
    let local = input.effects(&game, None, &mut Vec::new())?;
    let preview = rows
        .into_iter()
        .enumerate()
        .map(|(i, id)| reward_row(i as u32 + 1, &[(6, id, 1)]))
        .collect::<Result<Vec<_>>>()?;
    input.choice_reward_array = Some(preview);
    let actual = input.effects(&game, None, &mut Vec::new())?;
    for (before, after) in local.iter().zip(&actual) {
        assert!(Effect::same_results(before, after));
    }
    let tucker = Effect::branch(&game, &local[0], 33)?;
    assert_eq!(tucker.hints.level(20046, 2), game.hints.level(20046, 2) + 1);
    for (chara, pos, rare) in [
        (1031, 3, 203111),
        (1040, 1, 202661),
        (1027, 5, 202451),
        (1069, 4, 203221),
        (1021, 2, 201612),
    ] {
        game.uma.uma_id = chara * 100 + 1;
        input.choice_reward_array = None;
        let linked = input.effects(&game, None, &mut Vec::new())?;
        let gains = linked[pos][0].preview(&game)?.1;
        assert!(matches!(gains.as_slice(), [EventGain::Tip { id, rarity: 2, levels: 1, .. }] if *id == rare));
    }
    input.choice_numbers.pop();
    assert!(input.effects(&game, None, &mut Vec::new()).is_err());
    Ok(())
}

#[test]
fn fixed_events_use_the_trainees_axis_and_the_common_shrine_rewards() -> Result<()> {
    let mut game = train(25)?;
    game.uma.uma_id = 101101;
    let mut input = event(3001, 501011101, &[1, 2, 3])?;
    let story = StoryStatus {
        id: input.story_id,
        choices: vec![
            vec![ura_choice("智力+10", [0, 0, 0, 0, 10, 0, 0, 0, 0, 0], &[])],
            vec![ura_choice("体力+20", [0, 0, 0, 0, 0, 0, 0, 20, 0, 0], &[])],
            vec![ura_choice("技能Pt+20", [0, 0, 0, 0, 0, 20, 0, 0, 0, 0], &[])],
        ],
        ..Default::default()
    };
    let initial = input.effects(&game, Some(&story), &mut Vec::new())?;
    assert_eq!(
        initial[0][0].preview(&game)?.1,
        [EventGain::StatusPt([0, 0, 0, 0, 25, 0])]
    );
    input.choice_reward_array = Some(vec![
        reward_row(1, &[(1, 5, 30)])?,
        reward_row(2, &[(1, 10, 20)])?,
        reward_row(3, &[(1, 30, 20)])?,
    ]);
    let observed = input.effects(&game, Some(&story), &mut Vec::new())?;
    assert_eq!(
        observed[0][0].preview(&game)?.1,
        [EventGain::StatusPt([0, 0, 0, 0, 30, 0])]
    );
    game.base.turn = 48;
    let shrine = event(3002, 501011102, &[2, 1, 3])?;
    let rows = shrine.effects(&game, None, &mut Vec::new())?;
    assert_eq!(rows[0][0].preview(&game)?.1, [EventGain::StatusPt([8, 8, 8, 8, 8, 0])]);
    game.uma.uma_id = 102902;
    assert!(shrine.effects(&game, None, &mut Vec::new()).is_err());
    Ok(())
}

#[test]
fn numbered_guest_bond_requires_a_matching_owner_and_is_not_credited() -> Result<()> {
    let game = train(19)?;
    let mut input = event(20000, 801026001, &[1, 2])?;
    input.support_card_id = 10032;
    let choice = ura_choice("智力+5、ミホノブルボン的羁绊+5", [0, 0, 0, 0, 5, 0, 0, 0, 5, 0], &[]);
    let story = StoryStatus {
        id: input.story_id,
        choices: vec![vec![choice.clone()], vec![choice]],
        ..Default::default()
    };
    let local = input.effects(&game, Some(&story), &mut Vec::new())?;
    let preview = input.preview(&game, &[reward_row(1, &[(1, 5, 5), (5, 1026, 5)])?], 1)?;
    assert!(Effect::same_results(&local[0], &preview));
    let next = Effect::branch(&game, &local[0], 21)?;
    assert_eq!(next.persons(), game.persons());
    input.support_card_id = 10001;
    assert!(input.effects(&game, Some(&story), &mut Vec::new()).is_err());
    Ok(())
}

#[test]
fn acupuncture_keeps_the_five_buttons_and_only_consumes_luck_on_a_blocked_result() -> Result<()> {
    let mut game = train(8)?;
    game.restore_conditions(&[26], &mut Vec::new())?;
    game.uma.vital = 58;
    game.uma.max_vital = 112;
    game.uma.motivation = 5;
    let mut warnings = Vec::new();
    let groups = needle()?.effects(&game, None, &mut warnings)?;
    assert_eq!(groups.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2, 2, 2, 1]);
    assert!(warnings.iter().any(|s| s.contains("40%")));
    for pair in &groups[..4] {
        assert_eq!((pair[0].weight(), pair[1].weight()), (Some(40), Some(60)));
    }
    let branch = |i: usize, result: usize| Effect::branch(&game, &groups[i][result..=result], 32);
    let first = branch(0, 1)?;
    assert_eq!(first.uma.vital, 58);
    assert_eq!(first.uma.motivation, 3);
    assert_eq!(first.uma.five_status, game.uma.five_status.map(|v| v - 15));
    assert_eq!(first.uma.flags.lucky_count, 0);
    assert!(first.uma.flags.ill.is_empty());
    let health = branch(2, 0)?;
    assert_eq!((health.uma.vital, health.uma.max_vital), (98, 120));
    assert_eq!(health.uma.flags.lucky_count, 1);
    let (preview, gains) = groups[2][0].preview(&game)?;
    assert!(matches!(preview, Preview::General(e, _) if e.choices[0][0].value.max_vital == 8));
    assert_eq!(gains, [EventGain::Vital(40, 40), EventGain::MaxVital(12, 8)]);
    let failed = branch(2, 1)?;
    assert_eq!((failed.uma.vital, failed.uma.motivation), (38, 3));
    assert!(!failed.uma.flags.bad_trainer);
    assert_eq!(failed.uma.flags.lucky_count, 0);
    assert!(branch(3, 0)?.uma.flags.aijiao);
    assert_eq!(branch(3, 1)?.uma.vital, 48);
    assert_eq!(branch(4, 0)?.uma.vital, 68);
    assert_eq!(game.uma.flags.lucky_count, 1);
    game.restore_conditions(&[4, 6], &mut Vec::new())?;
    let unprotected = needle()?.effects(&game, None, &mut Vec::new())?;
    let healed = Effect::branch(&game, &unprotected[2][..1], 32)?;
    assert!(healed.uma.flags.ill.is_empty() && !healed.uma.flags.bad_trainer);
    let sick = Effect::branch(&game, &unprotected[0][1..], 32)?;
    assert!(sick.uma.flags.ill.contains(Ill::NIGHT));
    Ok(())
}

#[test]
fn direct_recovery_skills_skip_learned_and_higher_skills_without_charging_points() -> Result<()> {
    let game = train(8)?;
    let skills = reward_row(2, &[(7, 200352, 0), (7, 200382, 0)])?;
    for (known, added) in [(vec![], 2), (vec![200351], 1), (vec![200352, 200381], 0)] {
        let input = needle()?.with_learned_skills(known);
        let local = input.effects(&game, None, &mut Vec::new())?;
        let rows = input.preview(&game, std::slice::from_ref(&skills), 2)?;
        assert!(Effect::same_results(&local[1][..1], &rows));
        let (preview, parts) = rows[0].preview(&game)?;
        assert!(matches!(preview, Preview::General(_, c) if c.skill_score == i32::from(added) * 217));
        let acquired = parts.iter().filter(|p| matches!(p, EventGain::Learned(_, true)));
        assert_eq!(acquired.count(), usize::from(added));
        let next = Effect::branch(&game, &rows, 12)?;
        assert_eq!(next.uma.skill_score - game.uma.skill_score, i32::from(added) * 217);
        assert_eq!(next.learned_skills.recovery - game.learned_skills.recovery, added);
        assert_eq!(next.uma.skill_pt, game.uma.skill_pt);
        assert_eq!(next.uma.total_hints, game.uma.total_hints);
    }
    for invalid in [
        vec![(7, 200352, 1)],
        vec![(7, 200352, 0), (7, 200352, 0)],
        vec![(7, 11111, 0)],
        vec![(40, 4, 25)],
        vec![(40, 8, 26)],
    ] {
        assert!(needle()?.preview(&game, &[reward_row(2, &invalid)?], 2).is_err());
    }
    Ok(())
}

#[test]
fn meal_matches_out_of_order_branches_without_overriding_explicit_or_conflicting_rows() -> Result<()> {
    let mut game = train(10)?;
    let mut input = event(7019, 501029516, &[2, 1])?;
    let normal = reward_row(1, &[(1, 10, 10), (1, 30, 5)])?;
    let win = [(1, 10, 30), (1, 30, 10)];
    let miss = [(1, 10, 30), (2, 1, 5), (1, 3, 5), (1, 30, 10), (40, 4, 26)];
    let success = reward_row(2, &win)?;
    let failure = reward_row(2, &miss)?;
    game.restore_conditions(&[], &mut Vec::new())?;
    assert!(input.preview(&game, std::slice::from_ref(&failure), 2).is_err());
    game.restore_conditions(&[26], &mut Vec::new())?;
    let local = input.effects(&game, None, &mut Vec::new())?;
    input.choice_reward_array = Some(vec![failure.clone(), normal.clone(), success]);
    let actual = input.effects(&game, None, &mut Vec::new())?;
    assert!(Effect::same_results(&actual[0], &local[0]));
    assert!(matches!(actual[0][1].preview(&game)?.1.last(), Some(EventGain::Protected(f)) if f.ill.contains(Ill::FAT)));
    for seed in 0..20 {
        assert_eq!(
            Effect::branch(&game, &actual[0], seed)?,
            Effect::branch(&game, &local[0], seed)?
        );
    }
    input.choice_reward_array = Some(vec![normal.clone(), failure.clone(), reward_row(2, &[(1, 10, 31)])?]);
    let different = input.effects(&game, None, &mut Vec::new())?;
    assert!(different[0].iter().all(|r| r.weight().is_none()));
    let win = weighted_row(2, &win, Some(88))?;
    input.choice_reward_array = Some(vec![normal.clone(), win.clone(), failure]);
    let partial = input.effects(&game, None, &mut Vec::new())?;
    assert_eq!((partial[0][0].weight(), partial[0][1].weight()), (Some(88), None));
    let miss = weighted_row(2, &miss, Some(12))?;
    input.choice_reward_array = Some(vec![normal, win, miss]);
    let mut warnings = Vec::new();
    let specified = input.effects(&game, None, &mut warnings)?;
    assert!(warnings.is_empty());
    assert_eq!(
        (specified[0][0].weight(), specified[0][1].weight()),
        (Some(88), Some(12))
    );
    Ok(())
}
