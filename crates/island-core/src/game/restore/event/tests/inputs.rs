use super::*;

fn before(story: Option<&StoryStatus>) -> EventSource<'_> {
    EventSource { story, after_action: false }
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

#[test]
fn ura_cross_checks_signed_text_before_using_structured_values() -> Result<()> {
    let game = train(1)?;
    let mut input = card_event()?;
    let known = ura_choice("技能Pt+15", [0, 0, 0, 0, 0, 15, 0, 0, 0, 0], &[]);
    let mut story = StoryStatus {
        id: input.story_id,
        choices: vec![vec![known.clone()], vec![known]],
        ..Default::default()
    };
    let values = [0, 5, 0, 0, 0, 0, 0, 0, 0, 0];
    for text in ["速度+５、耐力+5", "耐力＋６", "スタミナ−５", "全属性+5", "耐力+5~10"] {
        story.choices[0][0] = ura_choice(text, values, &[]);
        assert!(input.effects(&game, Some(&story), &mut Vec::new()).is_err(), "{text}");
    }
    for choice in [
        ura_choice("体力の最大値+12、体力+40", [0, 0, 0, 0, 0, 0, 0, 40, 0, 0], &[]),
        ura_choice("随机2项属性+5", [2, 2, 2, 2, 2, 0, 0, 0, 0, 0], &[]),
    ] {
        story.choices[0][0] = choice;
        assert!(input.effects(&game, Some(&story), &mut Vec::new()).is_err());
    }
    story.choices[0][0] = ura_choice("速度＋５、耐力+5", [5, 5, 0, 0, 0, 0, 0, 0, 0, 0], &[]);
    input.effects(&game, Some(&story), &mut Vec::new())?;
    story.choices[0][0].failed_effect = "体力−５".into();
    story.choices[0][0].failed_effect_value = story.choices[0][0].success_effect_value.clone();
    assert!(input.effects(&game, Some(&story), &mut Vec::new()).is_err());
    input.choice_reward_array = Some(vec![
        reward_row(1, &[(1, 1, 5), (1, 2, 5)])?,
        reward_row(2, &[(1, 30, 15)])?,
    ]);
    input.effects(&game, Some(&story), &mut Vec::new())?;
    Ok(())
}

#[test]
fn ura_tips_match_taiwan_groups_and_share_the_level_cap() -> Result<()> {
    let mut game = train(1)?;
    game.add_skill_hint(20135, 1, 4)?;
    game.add_skill_hint(20002, 1, 5)?;
    let input = card_event()?;
    let nutrition = ura_choice(
        "根性+10、「補充營養」的Hint Lv+1",
        [0, 0, 0, 10, 0, 0, 1, 0, 0, 0],
        &["栄養補給"],
    );
    let steps = ura_choice(
        "速度+10、「輕快步伐」的Hint Lv+1",
        [10, 0, 0, 0, 0, 0, 1, 0, 0, 0],
        &["軽やかステップ"],
    );
    let left = ura_choice("「逆時針○」的Hint Lv+1", [0, 0, 0, 0, 0, 0, 1, 0, 0, 0], &["左回り◯"]);
    let mut story = StoryStatus {
        id: input.story_id,
        choices: vec![vec![nutrition, steps], vec![left]],
        ..Default::default()
    };
    let groups = input.effects(&game, Some(&story), &mut Vec::new())?;
    assert_eq!(groups[0].len(), 2);
    for (index, group, id, axis) in [(0, 20135, 201352, 4), (1, 20114, 201142, 1)] {
        let row = &groups[0][index..=index];
        let preview = input.preview(&game, &[reward_row(1, &[(1, axis, 10), (6, id, 1)])?], 1)?;
        assert!(Effect::same_results(row, &preview));
        let mut next = Effect::branch(&game, row, 12)?;
        assert_eq!(next.hints.level(group, 1), game.hints.level(group, 1) + 1);
        assert_eq!(next.uma.total_hints, game.uma.total_hints + 1);
        if index == 0 {
            next.add_skill_hint(group, 1, 1)?;
            assert_eq!(next.uma.total_hints, game.uma.total_hints + 1);
        }
    }
    let Preview::General(data, _) = groups[1][0].preview(&game)?.0 else {
        bail!("URA 灵感结果应为普通奖励");
    };
    assert_eq!(data.choices[0][0].value.hint_level, 0);
    assert_eq!(
        Effect::branch(&game, &groups[1], 17)?.uma.total_hints,
        game.uma.total_hints
    );
    for names in [vec![], vec!["未知技能"], vec!["栄養補給"], vec!["左回り◯", "栄養補給"]] {
        story.choices[1][0] = ura_choice("「逆時針○」的Hint Lv+1", [0, 0, 0, 0, 0, 0, 1, 0, 0, 0], &names);
        assert!(input.effects(&game, Some(&story), &mut Vec::new()).is_err());
    }
    Ok(())
}

#[test]
fn ura_result_identity_includes_each_skill_and_rejects_ambiguous_names() -> Result<()> {
    let game = train(1)?;
    let input = card_event()?;
    let hint = |text, names: &[&str]| ura_choice(text, [0, 0, 0, 0, 0, 0, 1, 0, 0, 0], names);
    let left = hint("「逆時針○」的Hint Lv+1", &["左回り◯"]);
    let steps = hint("「輕快步伐」的Hint Lv+1", &["軽やかステップ"]);
    let both = hint(
        "「逆時針○」的Hint Lv+1、「輕快步伐」的Hint Lv+1",
        &["左回り◯", "軽やかステップ"],
    );
    let mut story = StoryStatus {
        id: input.story_id,
        choices: vec![vec![left, steps], vec![both]],
        ..Default::default()
    };
    let groups = input.effects(&game, Some(&story), &mut Vec::new())?;
    assert_eq!(groups[0].len(), 2);
    let next = Effect::branch(&game, &groups[1], 40)?;
    assert_eq!(next.hints.level(20002, 1), 1);
    assert_eq!(next.hints.level(20114, 1), 1);
    assert_eq!(next.uma.total_hints - game.uma.total_hints, 2);
    // 同名固有和继承技能不能仅凭名字确定技能编号。
    story.choices[1][0] = hint("", &["シューティングスター"]);
    assert!(input.effects(&game, Some(&story), &mut Vec::new()).is_err());
    Ok(())
}

#[test]
fn validation_checks_identity_buttons_and_action_timing() -> Result<()> {
    let mut input = card_event()?;
    let source = before(None);
    input.validate(&source)?;
    for numbers in [vec![], vec![1], vec![0, 2], vec![1, 1]] {
        input.choice_numbers = numbers;
        assert!(input.validate(&source).is_err());
    }
    input.choice_numbers = vec![3, 1];
    input.event_id = 0;
    assert!(input.validate(&source).is_err());
    input.event_id = 3001;
    input.story_id = 0;
    assert!(input.validate(&source).is_err());
    input.story_id = 830263002;
    input.last_command_id = Some(101);
    assert!(input.validate(&source).is_err());
    let after = EventSource {
        story: None,
        after_action: true,
    };
    input.validate(&after)?;
    input.choice_reward_array = Some(vec![reward_row(2, &[(1, 1, 5)])?]);
    assert!(input.validate(&after).is_err());
    Ok(())
}

#[test]
fn buttons_use_first_nonblank_text_and_keep_order_with_missing_data() -> Result<()> {
    let mut input = card_event()?;
    input.choice_numbers.reverse();
    let blank = StoryChoice {
        option: "  ".into(),
        ..Default::default()
    };
    let mut story = StoryStatus {
        id: input.story_id,
        choices: vec![
            vec![blank.clone()],
            vec![
                blank,
                StoryChoice {
                    option: "  选项乙  ".into(),
                    ..Default::default()
                },
            ],
        ],
        ..Default::default()
    };
    let unlabeled = [(2, None), (1, None)];
    assert_eq!(input.buttons(None).collect::<Vec<_>>(), unlabeled);
    assert_eq!(
        input.buttons(Some(&story)).collect::<Vec<_>>(),
        [(2, Some("选项乙")), (1, None)]
    );
    story.id += 1;
    assert_eq!(input.buttons(Some(&story)).collect::<Vec<_>>(), unlabeled);
    assert!(input.validate(&before(Some(&story))).is_err());
    Ok(())
}

#[test]
fn groups_preserve_button_order_and_restrict_search_to_verified_timing() -> Result<()> {
    let mut game = train(8)?;
    let mut input = card_event()?;
    assert!(!input.has_preview());
    assert!(input.groups(&game, before(None), &mut Vec::new()).is_err());
    let first = reward_row(1, &[(1, 30, 3)])?;
    input.choice_reward_array = Some(vec![first.clone()]);
    assert!(input.groups(&game, before(None), &mut Vec::new()).is_err());
    input.choice_numbers.reverse();
    input.choice_reward_array = Some(vec![first.clone(), reward_row(2, &[(1, 30, 8)])?, first]);
    assert!(input.has_preview());
    let mut warnings = Vec::new();
    let (groups, searchable) = input.groups(&game, before(None), &mut warnings)?;
    assert!(searchable && warnings.is_empty());
    assert_eq!((groups.len(), groups[0].len(), groups[1].len()), (2, 1, 1));
    let pt = |n| [EventGain::StatusPt([0, 0, 0, 0, 0, n])];
    assert_eq!(groups[0][0].preview(&game)?.1, pt(8));
    assert_eq!(groups[1][0].preview(&game)?.1, pt(3));
    input.remaining_events = 1;
    assert!(!input.groups(&game, before(None), &mut warnings)?.1);
    assert!(warnings.iter().any(|s| s.contains("队列")));
    input.remaining_events = 0;
    input.play_timing = 6;
    assert!(!input.groups(&game, before(None), &mut warnings)?.1);
    assert!(warnings.iter().any(|s| s.contains("阶段")));
    action_taken(&mut game)?;
    for (day, timing, expected) in [(8, 1, false), (8, 6, true), (8, 10, true), (78, 6, false)] {
        game.base.turn = day - 1;
        input.play_timing = timing;
        let source = EventSource {
            story: None,
            after_action: true,
        };
        warnings.clear();
        assert_eq!(input.groups(&game, source, &mut warnings)?.1, expected);
        assert_eq!(warnings.is_empty(), expected);
    }
    Ok(())
}

#[test]
fn ura_deduplicates_equal_effects_and_never_overrides_a_preview() -> Result<()> {
    let game = train(8)?;
    let mut input = card_event()?;
    let points = |pt| StoryEffectValue {
        values: vec![0, 0, 0, 0, 0, pt, 0, 0, 0, 0],
        ..Default::default()
    };
    let known = StoryChoice {
        success_effect_value: Some(points(5)),
        failed_effect_value: Some(points(5)),
        ..Default::default()
    };
    let mut story = StoryStatus {
        id: input.story_id,
        choices: vec![vec![known.clone(), known.clone()], vec![known]],
        ..Default::default()
    };
    story.choices[1][0].failed_effect_value = Some(points(10));
    let mut warnings = Vec::new();
    let (groups, _) = input.groups(&game, before(Some(&story)), &mut warnings)?;
    assert_eq!((groups[0].len(), groups[1].len()), (1, 2));
    assert!(warnings.iter().any(|s| s.contains("URA")));
    for invalid in [
        points(0),
        points(1001),
        StoryEffectValue {
            values: vec![1; 9],
            ..Default::default()
        },
        StoryEffectValue {
            extras: vec!["未知效果".into()],
            ..points(5)
        },
        StoryEffectValue {
            buff_name: Some("未知状态".into()),
            ..points(5)
        },
    ] {
        story.choices[0][0].success_effect_value = Some(invalid);
        assert!(input.groups(&game, before(Some(&story)), &mut Vec::new()).is_err());
    }
    input.choice_reward_array = Some(vec![reward_row(1, &[(1, 30, 9)])?, reward_row(2, &[(1, 30, 7)])?]);
    warnings.clear();
    let (groups, searchable) = input.groups(&game, before(Some(&story)), &mut warnings)?;
    assert!(searchable && warnings.is_empty());
    let expected = [EventGain::StatusPt([0, 0, 0, 0, 0, 9])];
    assert_eq!(groups[0][0].preview(&game)?.1, expected);
    Ok(())
}
