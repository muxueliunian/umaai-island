use super::*;

fn before(story: Option<&StoryStatus>) -> EventSource<'_> {
    EventSource { story, after_action: false }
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
    assert_eq!(groups[0][0].preview(&game)?.1, "技能Pt+8");
    assert_eq!(groups[1][0].preview(&game)?.1, "技能Pt+3");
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
    assert_eq!(groups[0][0].preview(&game)?.1, "技能Pt+9");
    Ok(())
}
