use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai_core::Data;
use umasim::game::{Game, PersonType};

use super::*;
use crate::game::test_game;
use crate::game::{Action, BuildPlan, IslandGame, LearnedSkills, Participants, Stage};

const SPEED: Position = Position {
    slot: 0,
    location: Some(0),
    island: false,
};

fn conditions(participants: &Participants) -> TrainingConditions<'_> {
    TrainingConditions {
        participants,
        ordinary_level: Some(5),
        vital: 100,
        max_vital: 100,
        fans: Some(0),
        friend_counts: [0; 6],
        learned_skills: LearnedSkills::default(),
    }
}

fn full_level(game: &IslandGame, card: &SupportCard, state: &TrainingConditions<'_>) -> Result<Resolved> {
    let panel = game.data.card_effects(card.card_id, card.rank, None, false)?;
    resolve_card(&game.base.deck, card, &panel, state, SPEED)
}

fn dynamic(
    card: &SupportCard,
    deck: &[SupportCard],
    state: &TrainingConditions<'_>,
    position: Position,
) -> Result<CardTrainingEffect> {
    let mut effect = CardTrainingEffect::default();
    unique::resolve(card, deck, state, position, &mut effect)?;
    Ok(effect)
}

#[test]
fn five_high_motivation_cards_at_worst_mood_still_complete_training() -> Result<()> {
    let fixture = test_game()?;
    let mut game = IslandGame::newgame(
        102902,
        &[302754, 303144, 303124, 300264, 200134, 302574],
        fixture.base.inherit.clone(),
        &fixture.base.race_grades,
        fixture.data.clone(),
    )?;
    game.set_rule_master(42);
    let mut rng = StdRng::seed_from_u64(42);
    while (game.day()?, game.stage) != (7, Stage::Train) {
        game.run_stage(&umasim::trainer::RandomTrainer, &mut rng)?;
        assert!(game.next());
    }
    game.reset_distribution();
    game.house.clear();
    game.base.distribution[0] = vec![0, 1, 2, 3, 4];
    game.base.uma.vital = 100;
    let speed = Action::Train(0);
    let group = game.participants(&speed)?;
    let effects = SupportEffects::resolve(&game.base.deck, &game.card_effects, &conditions(&group), false)?;
    assert_eq!(effects.rates(0).motivation, 420);
    game.base.uma.motivation = 2;
    assert!(game.training_preview(&speed)?.lower[0] > 0);
    game.base.uma.motivation = 1;
    let preview = game.training_preview(&speed)?;
    assert_eq!(preview.raw_gain, [0; 6]);
    assert_eq!(preview.failure_rate, 0);
    assert!(preview.development > 0 && preview.vitality < 0);
    let before = game.clone();
    game.roll_training(&speed, &mut rng)?;
    assert_eq!(game.uma().five_status, before.uma().five_status);
    assert_eq!(game.uma().skill_pt, before.uma().skill_pt);
    assert_eq!(game.uma().vital, before.uma().vital + preview.vitality);
    assert_eq!(
        game.progress()?.view().points,
        before.progress()?.view().points + u32::from(preview.development)
    );
    assert!(game.persons[0].friendship > before.persons[0].friendship);
    Ok(())
}

#[test]
fn keeps_fractional_vital_cost_reduction_until_the_final_operation() -> Result<()> {
    let mut effects = SupportEffects::default();
    push_effect(&mut effects.cost_drops, 2020)?;
    assert_eq!(effects.vitality(-20)?, -15);
    Ok(())
}

#[test]
fn six_cards_fill_each_effect_list_without_losing_order_or_accepting_excess() -> Result<()> {
    let mut effects = SupportEffects::default();
    for i in 0..6 {
        let factor = &mut effects.factors[i];
        let items = [20 + i as i32, 10, 30, 15, 0, 0, 25, 5, 10, 0, 12, 6];
        for value in items {
            push_effect(&mut factor.friendship, value)?;
        }
        let error = push_effect(&mut factor.friendship, 1)
            .err()
            .context("友情项超限应报错")?;
        assert_eq!(error.to_string(), "支援效果项数超限");
        assert_eq!(effects.rates(i).friendship.as_slice(), items);
    }
    for drops in [&mut effects.failure_drops, &mut effects.cost_drops] {
        let items = [100, 200, 300, 400, 500, 600];
        for value in items {
            push_effect(drops, value)?;
        }
        assert!(push_effect(drops, 1).is_err());
        assert_eq!(drops.as_slice(), items);
    }
    assert_eq!(effects.failure(0, 520, 0)?, 80);
    assert_eq!(effects.vitality(-20)?, -16);
    Ok(())
}

#[test]
fn invalid_drops_are_checked_when_the_corresponding_rate_is_used() -> Result<()> {
    for invalid in [-1, 10_001] {
        let mut effects = SupportEffects::default();
        push_effect(&mut effects.failure_drops, invalid)?;
        push_effect(&mut effects.cost_drops, invalid)?;
        assert!(effects.failure(52, 520, 0).is_err());
        assert!(effects.vitality(-20).is_err());
        assert_eq!(effects.vitality(0)?, 0);
        assert_eq!(effects.vitality(5)?, 5);
    }
    Ok(())
}

#[test]
fn region_controls_unlock_and_friendship_uses_two_factors() -> Result<()> {
    let game = test_game()?;
    let participants = Participants::default();
    let resolve = |card: &SupportCard, tw| {
        let panel = game.data.card_effects(card.card_id, card.rank, None, tw)?;
        resolve_card(&game.base.deck, card, &panel, &conditions(&participants), SPEED)
    };
    let guts = SupportCard::new(300194)?;
    let card = resolve(&guts, false)?;
    assert_eq!(card.parts.map(|p| p.friendship), [20, 10]);
    for (rank, expected) in [1, 2, 2].into_iter().enumerate() {
        let card = SupportCard::new(300440 + rank as u32)?;
        assert_eq!(resolve(&card, false)?.bonus[0], expected);
    }
    for (rank, expected) in [0, 1, 2].into_iter().enumerate() {
        let card = SupportCard::new(300440 + rank as u32)?;
        assert_eq!(resolve(&card, true)?.bonus[0], expected);
    }
    Ok(())
}

#[test]
fn learned_skills_are_separate_counts_with_per_card_limits() -> Result<()> {
    let game = test_game()?;
    let participants = Participants::default();
    let mut state = conditions(&participants);
    // 下标 0..=4 为五维，5 为训练百分数。先核对三类不同数量，再独立核对每张卡的上限。
    for (id, target, partial, limit) in [
        (30134, 5, 4, 20),
        (30142, 1, 3, 3),
        (30154, 0, 3, 3),
        (30166, 5, 5, 15),
        (30170, 0, 1, 3),
        (30175, 2, 2, 3),
        (30210, 0, 1, 3),
        (30223, 5, 4, 20),
        (30227, 4, 1, 3),
        (30229, 4, 1, 3),
    ] {
        let card = SupportCard::new(id * 10 + 4)?;
        for (skills, value) in [
            (LearnedSkills::default(), 0),
            (LearnedSkills::new(1, 2, 3), partial),
            (LearnedSkills::new(u16::MAX, u16::MAX, u16::MAX), limit),
        ] {
            state.learned_skills = skills;
            let result = full_level(&game, &card, &state)?;
            let mut bonus = card.card_value().bonus;
            if target < 5 {
                bonus[target] += value;
            }
            assert_eq!(result.bonus, bonus, "{id} 基础加成");
            assert_eq!(result.parts[1].training, if target == 5 { value } else { 0 }, "{id}");
        }
    }
    Ok(())
}

#[test]
fn locked_dynamic_effect_is_skipped_until_the_taiwan_level_threshold() -> Result<()> {
    let game = test_game()?;
    let participants = Participants::default();
    let mut state = conditions(&participants);
    state.learned_skills = LearnedSkills::new(3, 0, 0);
    let card = SupportCard::new(302274)?;
    for (level, expected) in [(1, 0), (29, 0), (30, 3), (50, 3)] {
        let panel = game.data.card_effects(30227, 4, Some(level), true)?;
        let actual = resolve_card(&game.base.deck, &card, &panel, &state, SPEED)?;
        assert_eq!(actual.bonus[4], panel.regular.bonus[4] + expected);
    }
    Ok(())
}

#[test]
fn maximum_and_current_vitality_use_different_units_and_rounding() -> Result<()> {
    let game = test_game()?;
    let participants = Participants::default();
    let mut state = conditions(&participants);
    let training = |id: u32, state: &TrainingConditions<'_>| -> Result<i32> {
        let card = SupportCard::new(id * 10 + 4)?;
        Ok(full_level(&game, &card, state)?.parts[1].training)
    };
    state.vital = 0;
    for (maximum, expected) in [
        (100, 5),
        (101, 5),
        (102, 6),
        (103, 7),
        (104, 8),
        (119, 19),
        (120, 20),
        (121, 20),
        (i32::MAX, 20),
    ] {
        state.max_vital = maximum;
        for id in [30095, 30132] {
            assert_eq!(training(id, &state)?, expected, "{id} 最大体力 {maximum}");
        }
    }
    state.max_vital = 120;
    for (vital, expected) in [
        (0, 0),
        (1, 1),
        (5, 1),
        (6, 2),
        (90, 18),
        (95, 19),
        (96, 20),
        (99, 20),
        (100, 20),
        (120, 20),
    ] {
        state.vital = vital;
        for id in [30115, 30169] {
            assert_eq!(training(id, &state)?, expected, "{id} 当前体力 {vital}");
        }
    }
    for vital in [i32::MIN, -1, 121, i32::MAX] {
        state.vital = vital;
        assert!(training(30115, &state).is_err());
    }
    state.max_vital = i32::MIN;
    assert!(training(30095, &state).is_err());
    Ok(())
}

// 首期先建海之家再建速、耐。给定 T3–6 的单回合发展 Pt，分别构成 200 或 400 节点后的面板。
fn first_period_board(deck: [u32; 6], gain: u16) -> Result<IslandGame> {
    first_period_facilities(deck, gain, [10110, 10210])
}

fn first_period_facilities(deck: [u32; 6], gain: u16, outside: [u16; 2]) -> Result<IslandGame> {
    let fixture = test_game()?;
    let data = fixture.data.clone();
    let mut game = IslandGame::newgame(
        105202,
        &deck,
        fixture.base.inherit.clone(),
        &fixture.base.race_grades,
        data.clone(),
    )?;
    let plan = BuildPlan::ordered(&[10610, outside[0], outside[1]])?;
    for day in 1..=6 {
        game.base.turn = i32::from(day) - 1;
        if day == 3 {
            game.prepare_roster(&mut StdRng::seed_from_u64(7))?;
            game.progress_mut()?.commit(&data, day, &plan)?;
        }
        let progress = game.progress_mut()?;
        progress.record(day, if day < 3 { 0 } else { gain }, false)?;
        progress.end(day)?;
    }
    game.base.turn = 6;
    game.stage = Stage::Train;
    game.reset_distribution();
    game.house.clear();
    Ok(game)
}

#[test]
fn test14_house_wisdom_uses_only_learned_speed_skills() -> Result<()> {
    // 对照 docs/umasim-comparison.md 第 14 号首例。用塔克替换未参训的 30248，固定首期预算档。
    let mut game = first_period_board([302574, 301794, 302014, 302274, 302554, 301554], 60)?;
    game.house = vec![1, 2, 3, 4, 5];
    game.base.uma.motivation = 5;
    game.base.uma.skill_pt = 4200;
    game.base.deck[3].total_hints = 15;
    game.add_skill_hint(20295, 1, 5)?;
    let action = Action::IslandTrain;
    assert_eq!(game.training_preview(&action)?.lower[4], 17);
    for (speed, wisdom) in [(0, 17), (1, 19), (2, 20), (3, 21), (4, 21)] {
        game.set_learned_skills(LearnedSkills::new(speed, 5, 5));
        let before = game.clone();
        let preview = game.training_preview(&action)?;
        assert_eq!(preview.lower, [12, 8, 6, 6, wisdom, 19]);
        assert_eq!(preview.upper, [0, 0, 0, 0, wisdom / 20, 0]);
        assert_eq!(game, before);
    }
    game.set_learned_skills(LearnedSkills::new(3, 0, 0));
    let before = game.base.uma.five_status[4];
    game.settle_training(&action, true, &mut StdRng::seed_from_u64(14))?;
    assert_eq!(game.base.uma.five_status[4] - before, 22);
    Ok(())
}

#[test]
fn total_friendship_counts_absent_supports_and_rounds_before_island_scaling() -> Result<()> {
    let mut game = first_period_board([302084, 301794, 302014, 302274, 302554, 302574], 60)?;
    game.house = vec![0];
    let participants = game.participants(&Action::IslandTrain)?;
    assert_eq!(participants.support_count(), 1);
    let state = conditions(&participants);
    for (total, expected) in [
        (0, 0),
        (29, 0),
        (30, 1),
        (59, 1),
        (60, 2),
        (599, 19),
        (600, 20),
        (150, 5),
    ] {
        for (index, support) in game.base.deck.iter_mut().enumerate() {
            // 先给未参训的塔克加牵绊。满 600 时连参训卡本身也需计入。
            support.friendship = (total - (5 - index as i32) * 100).clamp(0, 100);
        }
        for id in [30099, 30111, 30208] {
            let card = SupportCard::new(id * 10 + 4)?;
            let result = full_level(&game, &card, &state)?;
            assert_eq!(result.parts[1].training, expected, "{id} 总牵绊 {total}");
        }
    }
    // 屋内耐力按 15% 权重分别换算 30208 的面板 10 和固有 5，得到 1 + 0。
    let effects = SupportEffects::resolve(&game.base.deck, &game.card_effects, &state, true)?;
    assert_eq!(std::array::from_fn(|i| effects.rates(i).training), [3, 1, 3, 1, 1, 10]);
    game.base.deck[5].friendship = 101;
    assert!(SupportEffects::resolve(&game.base.deck, &game.card_effects, &state, true).is_err());
    Ok(())
}

#[test]
fn participant_count_includes_indoor_cards_and_tucker_once_but_excludes_pj_and_staff() -> Result<()> {
    let mut game = first_period_board([301024, 301794, 302014, 302274, 302554, 302574], 100)?;
    let pj = game.person_index_of_type(PersonType::Npc).context("额外 PJ")?;
    let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")?;
    let reporter = game.person_index_of_type(PersonType::Reporter).context("记者")?;
    game.base.distribution[0] = vec![0, 1, pj as i32, chair as i32, reporter as i32];
    game.base.distribution[1] = vec![1, 2];
    game.house = vec![3, 5, pj + 1];
    let percent = |game: &IslandGame, action: &Action| -> Result<i32> {
        let group = game.participants(action)?;
        let deck = &game.base.deck;
        let result = resolve_card(deck, &deck[0], &game.card_effects[0], &conditions(&group), SPEED)?;
        Ok(result.parts[1].training)
    };
    assert_eq!(percent(&game, &Action::Train(0))?, 10);
    assert_eq!(percent(&game, &Action::IslandTrain)?, 25);
    game.house.push(4);
    assert_eq!(percent(&game, &Action::IslandTrain)?, 30);
    game.base.distribution[0] = vec![0];
    assert_eq!(percent(&game, &Action::Train(0))?, 5);
    Ok(())
}

#[test]
fn fans_use_complete_steps_and_default_to_zero() -> Result<()> {
    let mut game = first_period_board([300864, 301794, 302014, 302274, 302554, 302574], 100)?;
    game.base.distribution[0] = vec![0];
    let deck = &game.base.deck;
    let group = game.participants(&Action::IslandTrain)?;
    let mut state = conditions(&group);
    for (fans, expected) in [
        (0, 0),
        (9999, 0),
        (10_000, 1),
        (19_999, 1),
        (199_999, 19),
        (200_000, 20),
        (u32::MAX, 20),
    ] {
        state.fans = Some(fans);
        let result = resolve_card(deck, &deck[0], &game.card_effects[0], &state, SPEED)?;
        assert_eq!(result.parts[1].training, expected, "{fans} 粉丝");
    }
    state.fans = Some(199_999);
    let effects = SupportEffects::resolve(deck, &game.card_effects, &state, true)?;
    assert_eq!(std::array::from_fn(|i| effects.rates(i).training), [11, 0, 7, 0, 0, 9]);
    state.fans = None;
    let effect = dynamic(&deck[0], deck, &state, SPEED)?;
    assert_eq!(effect, CardTrainingEffect::default());
    Ok(())
}

#[test]
fn off_specialty_requires_bond_and_a_known_training_position() -> Result<()> {
    let mut game = first_period_board([300834, 301794, 302014, 302274, 302554, 302574], 100)?;
    let percent = |game: &IslandGame, action: Action| -> Result<i32> {
        let group = game.participants(&action)?;
        let island = action == Action::IslandTrain;
        let effects = SupportEffects::resolve(&game.base.deck, &game.card_effects, &conditions(&group), island)?;
        Ok(effects.rates(0).training)
    };
    for turn in [6, 36] {
        game.base.turn = turn;
        game.reset_distribution();
        game.base.distribution[0] = vec![0];
        for (bond, expected) in [(79, 0), (80, 20), (100, 20)] {
            game.base.deck[0].friendship = bond;
            game.persons[0].friendship = bond;
            assert_eq!(percent(&game, Action::Train(0))?, expected);
        }
        game.reset_distribution();
        game.base.distribution[3] = vec![0];
        assert_eq!(percent(&game, Action::Train(3))?, 0);
    }
    game.base.turn = 6;
    for indoor in [false, true] {
        game.reset_distribution();
        if indoor {
            game.house = vec![0];
        } else {
            game.base.distribution[0] = vec![0];
        }
        game.base.deck[0].friendship = 79;
        assert_eq!(percent(&game, Action::IslandTrain)?, 0);
        game.base.deck[0].friendship = 80;
        assert_eq!(percent(&game, Action::IslandTrain)?, 0);
    }
    Ok(())
}

#[test]
fn threshold_preserves_actual_level_and_both_30137_conditions() -> Result<()> {
    let game = test_game()?;
    let participants = Participants::default();
    let state = conditions(&participants);
    let mut card = SupportCard::new(301374)?;
    card.friendship = 100;
    for (level, unlocked) in [(29, false), (30, true)] {
        let panel = game.data.card_effects(30137, 4, Some(level), true)?;
        let result = resolve_card(&game.base.deck, &card, &panel, &state, SPEED)?;
        assert_eq!(result.parts[0].friendship, 15);
        assert_eq!(result.parts[1].friendship, if unlocked { 10 } else { 0 });
        assert_eq!(result.parts[1].motivation, if unlocked { 15 } else { 0 });
        assert_eq!(result.bonus[5], i32::from(unlocked));
    }
    Ok(())
}

#[test]
fn group_card_applies_both_full_bond_conditions_and_scales_each_friendship_factor() -> Result<()> {
    let mut game = first_period_board([301374, 301794, 302014, 302274, 302554, 302574], 100)?;
    game.base.distribution[0] = vec![0];
    game.base.friend.group_buff_turn = 1;
    for bond in [99, 100] {
        game.base.deck[0].friendship = bond;
        game.persons[0].friendship = bond;
        let group = game.participants(&Action::IslandTrain)?;
        let state = conditions(&group);
        let deck = &game.base.deck;
        let result = SupportEffects::resolve(deck, &game.card_effects, &state, true)?;
        let speed = result.rates(0);
        let pt = result.rates(5);
        if bond == 99 {
            assert_eq!(speed.friendship.as_slice(), [12]);
            assert_eq!((speed.motivation, result.flat[5]), (0, 0));
        } else {
            assert_eq!(speed.friendship.as_slice(), [12, 6]);
            assert_eq!(pt.friendship.as_slice(), [10, 5]);
            assert_eq!(result.rates(1).friendship.as_slice(), [0, 0]);
            assert_eq!((speed.motivation, pt.motivation, result.flat[5]), (9, 7, 1));
        }
    }
    // 团体效果结束后仍有干劲效果和技能 Pt，友情不参与乘算。
    game.base.friend.group_buff_turn = 0;
    let group = game.participants(&Action::Train(0))?;
    let result = SupportEffects::resolve(&game.base.deck, &game.card_effects, &conditions(&group), false)?;
    assert!(result.rates(0).friendship.as_slice().is_empty());
    assert_eq!((result.rates(0).motivation, result.flat[5]), (15, 1));
    Ok(())
}

#[test]
fn ordinary_and_camp_share_rates_but_keep_each_flat_bonus() -> Result<()> {
    let deck = [300944, 301124, 300264, 302274, 302554, 302574];
    let mut game = first_period_facilities(deck, 100, [10410, 10510])?;
    // 站位逆序。两张根性卡各有常规与固有友情，第三张卡提供干劲和训练效果。
    game.base.distribution[3] = vec![2, 1, 0];
    for (turn, level) in [(6, Some(5)), (36, None)] {
        game.base.turn = turn;
        for bond in [0, 80] {
            for slot in 0..2 {
                game.base.deck[slot].friendship = bond;
                game.persons[slot].friendship = bond;
            }
            let group = game.participants(&Action::Train(3))?;
            let mut state = conditions(&group);
            state.ordinary_level = level;
            state.vital = 30;
            state.friend_counts[1] = 1;
            let result = SupportEffects::resolve(&game.base.deck, &game.card_effects, &state, false)?;
            let expected: &[i32] = if bond == 80 { &[20, 15, 25, 3] } else { &[] };
            for i in 0..6 {
                let factor = result.rates(i);
                assert_eq!((factor.training, factor.motivation), (20, 75));
                assert_eq!(factor.friendship.as_slice(), expected);
            }
            assert_eq!(result.flat, [4, 0, 1, 1, 0, 1]);
        }
    }
    Ok(())
}

#[test]
fn friendship_stacks_use_the_participating_slot_and_cap_before_multiplication() -> Result<()> {
    let deck = [300914, 301124, 302014, 302274, 302554, 302574];
    let mut game = first_period_facilities(deck, 100, [10410, 10510])?;
    for (slot, train, regular) in [(0, 4, 20), (1, 3, 25)] {
        game.reset_distribution();
        game.base.distribution[train] = vec![i32::try_from(slot)?];
        game.base.add_friendship(&mut game.persons, slot, 80);
        let deck = &game.base.deck;
        for turn in [6, 36] {
            game.base.turn = turn;
            let group = game.participants(&Action::Train(train as u8))?;
            let mut state = conditions(&group);
            state.friend_counts.fill(4);
            for (count, expected) in [(0, 0), (1, 3), (2, 6), (3, 9), (4, 12), (5, 15), (6, 15), (u8::MAX, 15)] {
                state.friend_counts[slot] = count;
                let result = SupportEffects::resolve(deck, &game.card_effects, &state, false)?;
                let factors = result.rates(train).friendship.as_slice();
                if count == 0 {
                    assert_eq!(factors, &[regular]);
                } else {
                    assert_eq!(factors, &[regular, expected]);
                }
            }
        }
        game.base.turn = 6;
        let group = game.participants(&Action::IslandTrain)?;
        assert!(group.is_shining(slot));
        let mut state = conditions(&group);
        SupportEffects::resolve(deck, &game.card_effects, &state, true)?;
        state.friend_counts[slot] = 1;
        let result = SupportEffects::resolve(deck, &game.card_effects, &state, true)?;
        assert_eq!(
            result.rates(train).friendship.as_slice(),
            [regular * ISLAND_SCALE[train][train] / 100]
        );
        game.reset_distribution();
        game.house = vec![slot];
        let indoor = game.participants(&Action::IslandTrain)?;
        state.participants = &indoor;
        let result = SupportEffects::resolve(&game.base.deck, &game.card_effects, &state, true)?;
        assert!(result.rates(train).friendship.as_slice().is_empty());
        game.house.clear();
    }
    Ok(())
}

#[test]
fn low_vitality_bonus_uses_base_friendship_above_thirty() -> Result<()> {
    let deck = [300944, 301124, 302014, 302274, 302554, 302574];
    let mut game = first_period_facilities(deck, 100, [10410, 10510])?;
    game.base.distribution[3] = vec![0, 1];
    game.base.add_friendship(&mut game.persons, 1, 80);
    let group = game.participants(&Action::Train(3))?;
    let result = SupportEffects::resolve(&game.base.deck, &game.card_effects, &conditions(&group), false)?;
    assert_eq!(result.rates(3).friendship.as_slice(), [25]);

    game.base.distribution[3] = vec![0];
    game.base.add_friendship(&mut game.persons, 0, 80);
    for action in [Action::Train(3), Action::IslandTrain] {
        let group = game.participants(&action)?;
        let mut state = conditions(&group);
        let island = action == Action::IslandTrain;
        for vital in [0, 29, 30] {
            state.vital = vital;
            let result = SupportEffects::resolve(&game.base.deck, &game.card_effects, &state, island)?;
            let expected = if island { [10, 7] } else { [20, 15] };
            assert_eq!(result.rates(3).friendship.as_slice(), expected);
        }
        for vital in [31, 100] {
            state.vital = vital;
            let result = SupportEffects::resolve(&game.base.deck, &game.card_effects, &state, island)?;
            let expected = if island { [10] } else { [20] };
            assert_eq!(result.rates(3).friendship.as_slice(), expected);
        }
    }
    Ok(())
}

#[test]
fn other_stages_do_not_duplicate_training_bonuses_or_accept_unknown_parameters() -> Result<()> {
    let game = test_game()?;
    let participants = Participants::default();
    let state = conditions(&participants);
    for id in [30108, 30146, 30148, 30160, 30188, 30207] {
        let mut card = SupportCard::new(id * 10 + 4)?;
        card.friendship = 100;
        let effect = dynamic(&card, &game.base.deck, &state, SPEED)?;
        assert_eq!(effect, CardTrainingEffect::default(), "{id}");
    }
    for (kind, params) in [
        (1, vec![101, 80]),
        (2, vec![101, 100, 30, 1, 999, 10]),
        (3, vec![102, 80, 20, 1, 0, 0]),
        (4, vec![104, 0, 20, 0, 0, 0]),
        (6, vec![106, 5, 8, 3, 0, 0]),
        (7, vec![107, 1, 10, 31, 15, 5]),
        (11, vec![111, 999, 5, 0, 0, 0]),
        (12, vec![112, 50, 0, 0, 0, 0]),
        (13, vec![113, 999, 60, 0, 0, 0]),
        (15, vec![115, 14, 6, 0, 0, 0]),
        (17, vec![117, 8, 25, 10, 0, 0]),
        (18, vec![118, 1, 70, 0, 0, 0]),
        (19, vec![119, 50, 1, 70, 0, 0]),
        (22, vec![121, 1, 3, 0, 0, 0]),
        (24, vec![124, 8, 25, 0, 0, 0]),
        (999, vec![]),
    ] {
        let mut card = SupportCard::new(300914)?;
        // 引擎按进程期借用卡表。仅替换测试卡自己的引用，避免修改其他测试共享的原始行。
        let mut row = card.data.clone();
        row.unique_effect_type = kind;
        row.unique_effect_param = params;
        card.data = Box::leak(Box::new(row));
        let result = dynamic(&card, &game.base.deck, &state, SPEED);
        if kind >= 24 {
            assert_eq!(result?, CardTrainingEffect::default());
            continue;
        }
        let error = result.expect_err("已知固有参数异常必须拒绝");
        let message = error.to_string();
        assert!(message.contains(&format!("卡 30091 的固有类型 {kind}")), "{message}");
        assert!(message.contains("不匹配"));
    }
    Ok(())
}

#[test]
fn all_cards_resolve_without_fans_or_shining() -> Result<()> {
    let game = test_game()?;
    let participants = Participants::default();
    let mut state = conditions(&participants);
    state.fans = None;
    let cards = &Data::get()?.card;
    assert!(cards.len() >= 563);
    for data in cards.values() {
        let id = data.card_id;
        for rank in 0..=4 {
            let card = SupportCard::new(id * 10 + rank)?;
            full_level(&game, &card, &state)?;
        }
    }
    Ok(())
}

#[test]
fn island_value_inputs_match_the_panel_with_duplicate_positions_and_tucker() -> Result<()> {
    let mut game = first_period_board([302424, 302464, 302484, 302564, 302574, 302644], 100)?;
    game.base.distribution[0] = vec![4, 2, 0];
    game.base.distribution[1] = vec![0];
    game.house = vec![5];
    for slot in [0, 2, 4, 5] {
        game.persons[slot].is_hint = true;
    }
    let action = Action::IslandTrain;
    let preview = game.training_preview(&action)?;
    let training = crate::game::Admission::new(&game).training_preview(&action)?;
    let (slots, collect_all) = training.hints();
    assert_eq!(preview.hint_candidates, [0, 2, 5]);
    assert_eq!(slots.len(), preview.hint_candidates.len());
    assert!(slots.eq(preview.hint_candidates.iter().copied()));
    assert_eq!(collect_all, preview.collect_all);
    assert_eq!(preview.partner_mask, 0b0011_0101);
    for slot in 0..6 {
        assert_eq!(training.has_support(slot), preview.partner_mask & (1 << slot) != 0);
    }
    assert!(!training.has_support(usize::MAX));
    assert_eq!(training.failure.rate, preview.failure_rate);
    assert_eq!(training.failure.vitality, preview.failure_vitality);
    assert_eq!(training.success.raw_gain, preview.raw_gain);
    assert_eq!(training.success.vitality, preview.vitality);
    assert_eq!(training.success.development, preview.development);
    Ok(())
}

#[test]
fn island_and_camp_skip_ordinary_levels_and_island_does_not_add_stacks() -> Result<()> {
    let mut rng = StdRng::seed_from_u64(111);
    for id in [301074, 301234] {
        let mut game = first_period_board([id, 301794, 302014, 302274, 302554, 302574], 100)?;
        game.base.distribution[0] = vec![0];
        assert!(game.training_preview(&Action::Train(0)).is_ok());
        let before = game.clone();
        let island = game.training_preview(&Action::IslandTrain)?;
        assert_eq!(game, before);
        game.base.train_level_count[0] = 16;
        assert_eq!(game.training_preview(&Action::IslandTrain)?, island);

        game.base.turn = 36;
        let camp = game.display_training(&Action::Train(0))?;
        game.base.train_level_count[0] = 0;
        assert_eq!(game.display_training(&Action::Train(0))?, camp);
        let group = game.participants(&Action::Train(0))?;
        let mut state = conditions(&group);
        state.ordinary_level = None;
        let card = &game.base.deck[0];
        let actual = dynamic(card, &game.base.deck, &state, SPEED)?;
        assert_eq!(actual, CardTrainingEffect::default());
    }
    let mut game = first_period_facilities([300914, 301794, 302014, 302274, 302554, 302574], 100, [10510, 10210])?;
    game.base.distribution[4] = vec![0];
    game.persons[0].friendship = 80;
    game.base.deck[0].friendship = 80;
    game.support_history.friend_counts[0] = 2;
    assert_eq!(game.progress()?.view().tickets, 1);
    game.settle_training(&Action::IslandTrain, true, &mut rng)?;
    assert_eq!(game.support_history.friend_counts[0], 2);
    assert_eq!(game.progress()?.view().tickets, 0);
    Ok(())
}
