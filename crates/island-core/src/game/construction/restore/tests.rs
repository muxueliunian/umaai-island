use super::*;
use crate::data::Facilities;
use crate::game::restore::{Effect, EventInput, EventSource};
use crate::game::{Action, IslandGame, Stage, TicketEffect, TurnOutcome, test_game};
use crate::testing;
use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::{FriendOutState, Game};
use umasim::search::FlatSearchGame;
use umasim::trainer::RandomTrainer;

fn fixture(period: Option<u8>, facilities: [u16; 6], budget: u32) -> ConstructionInput {
    ConstructionInput {
        period,
        facilities,
        pioneer_pt: 0,
        planning_cost: budget,
        tickets: Some(0),
        active_plan: Vec::new(),
        check_points: (1..period.unwrap_or(6))
            .map(|period| CheckPoint { period, result_state: 2 })
            .collect(),
        gain_shima_training_pt_array: vec![budget / 200 * 100, budget],
        settled: None,
    }
}

fn entry(priority: u8, prev_state_id: u16, target_state_id: u16) -> PlanEntry {
    PlanEntry {
        priority,
        facility_id: prev_state_id / 100,
        prev_state_id,
        target_state_id,
    }
}

fn planning(data: &IslandData, input: &ConstructionInput) -> Result<PlanningInput> {
    let mut legal_upgrades = Vec::new();
    let options = data.upgrade_options(&input.facilities)?;
    for (current_state_id, edges) in input.facilities.into_iter().zip(options) {
        for edge in edges {
            legal_upgrades.push(LegalUpgrade {
                facility_id: current_state_id / 100,
                current_state_id,
                target_state_id: edge.target(),
                cost: edge.cost().into(),
            });
        }
    }
    legal_upgrades.reverse();
    Ok(PlanningInput {
        period: input.period.context("缺少规划期次")?,
        planning_cost: input.planning_cost,
        legal_upgrades,
    })
}

#[test]
fn planning_windows_keep_the_right_action_day_and_validate_all_edges() -> Result<()> {
    let data = IslandData::load(testing::data_dir())?;
    let mut state = Construction::new(&data, 3)?;
    let first = fixture(Some(1), Facilities::INITIAL, 400);
    let panel = planning(&data, &first)?;
    assert!(state.restore(&data, 2, &first, Some(&panel)).is_err());
    state.restore(&data, 3, &first, Some(&panel))?;
    state.commit(&data, 3, &BuildPlan::ordered(&[10610, 10110, 10210])?)?;
    assert!(state.awaiting_action(3));

    let mut second = fixture(Some(2), [10110, 10210, 10300, 10400, 10500, 10610], 500);
    second.tickets = Some(1);
    let mut impossible = second.clone();
    impossible.facilities[0] = 10120;
    let wrong = planning(&data, &impossible)?;
    assert!(state.restore(&data, 12, &impossible, Some(&wrong)).is_err());
    let mut panel = planning(&data, &second)?;
    let plan = BuildPlan::ordered(&[10620, 10120, 10220])?;
    state.restore(&data, 12, &second, Some(&panel))?;
    panel.validate_plan(&plan, &data, &second.facilities)?;
    let short = BuildPlan::ordered(&[10620, 10120])?;
    assert!(panel.validate_plan(&short, &data, &second.facilities).is_err());
    state.commit(&data, 12, &plan)?;
    assert!(state.awaiting_action(13));
    assert_eq!(state.last_result(), Some((1, 2)));
    assert!(state.has_ticket());
    let saved = state.clone();
    panel.legal_upgrades[0].cost += 100;
    assert!(state.restore(&data, 12, &second, Some(&panel)).is_err());
    panel.legal_upgrades[0] = panel.legal_upgrades[1].clone();
    assert!(panel.validate_plan(&plan, &data, &second.facilities).is_err());
    panel.legal_upgrades.pop();
    assert!(state.restore(&data, 12, &second, Some(&panel)).is_err());
    assert_eq!(state, saved);
    Ok(())
}

fn costly_first_step() -> ConstructionInput {
    let mut input = fixture(Some(2), [10110, 10210, 10300, 10400, 10500, 10610], 500);
    input.active_plan = vec![entry(2, 10110, 10120), entry(3, 10210, 10220), entry(1, 10610, 10620)];
    input.pioneer_pt = 350;
    input
}

fn outing_near_half_line(tickets: u8) -> Result<(IslandGame, ConstructionInput)> {
    let mut game = test_game()?;
    game.use_taiwan_training()?;
    game.base.turn = 16;
    game.friend.out_state = FriendOutState::AfterUnlock;
    let mut input = costly_first_step();
    input.pioneer_pt = 150;
    input.tickets = Some(tickets);
    Ok((game, input))
}

#[test]
fn outing_preview_and_action_preserve_the_next_ticket_refresh() -> Result<()> {
    for (tickets, allow, gain) in [(0, true, 80), (1, true, 0), (0, false, 0)] {
        let (mut game, input) = outing_near_half_line(tickets)?;
        game.stage = Stage::Train;
        game.outcome = TurnOutcome::Ready;
        game.tucker_choices.gain_development[0] = allow;
        let data = game.data.clone();
        game.progress_mut()?.restore(&data, 17, &input, None)?;
        assert_eq!(game.tucker_outing_preview()?.1, gain);
        game.apply_root_action(&Action::TuckerOuting, &mut StdRng::seed_from_u64(13))?;
        assert_eq!(game.eval_state().points, input.pioneer_pt + u32::from(gain));
    }
    Ok(())
}

#[test]
fn outing_preserves_the_full_refresh_even_when_the_half_line_cannot_build() -> Result<()> {
    let (mut game, mut input) = outing_near_half_line(1)?;
    let data = game.data.clone();
    game.base.turn = 19;
    game.stage = Stage::End;
    input.pioneer_pt = 450;
    for settled in [None, Some(0), Some(200)] {
        input.settled = settled;
        let ambiguous = game.progress_mut()?.restore_after_action(&data, 20, &input)?;
        assert_eq!(ambiguous, settled.is_none());
        assert_eq!(game.outing_ticket(80)?, TicketEffect::Wasted);
        assert_eq!(game.outing_ticket(30)?, TicketEffect::Unchanged);
    }
    input.tickets = Some(0);
    game.progress_mut()?.restore_after_action(&data, 20, &input)?;
    assert_eq!(game.outing_ticket(80)?, TicketEffect::Earlier);
    Ok(())
}

#[test]
fn outing_does_not_save_a_refresh_beyond_the_last_island_trainings_reach() -> Result<()> {
    let (template, mut input) = outing_near_half_line(1)?;
    let data = template.data.clone();
    let mut game = IslandGame::newgame(
        100101,
        &[302604, 300624, 302634, 300194, 300440, 302574],
        template.base.inherit.clone(),
        &template.base.race_grades,
        data.clone(),
    )?;
    game.use_taiwan_training()?;
    game.base.turn = 22;
    game.stage = Stage::End;
    assert!(!game.projected_goal_race(23)? && !game.projected_goal_race(24)?);
    input.facilities = [10100, 10200, 10300, 10400, 10500, 10610];
    input.active_plan = vec![entry(1, 10610, 10620), entry(2, 10100, 10110), entry(3, 10200, 10210)];
    input.check_points[0].result_state = 1;
    input.settled = Some(200);
    // T24 只剩海之家五席，没有屋外友情，最多补 77 Pt。
    for (points, expected) in [(420, TicketEffect::Unchanged), (423, TicketEffect::Wasted)] {
        input.pioneer_pt = points;
        game.progress_mut()?.restore_after_action(&data, 23, &input)?;
        assert_eq!(game.max_island_development()?, 77);
        assert_eq!(game.outing_ticket(80)?, expected);
    }
    Ok(())
}

#[test]
fn last_action_cannot_save_a_refresh_for_the_next_period() -> Result<()> {
    let (mut game, mut input) = outing_near_half_line(1)?;
    let data = game.data.clone();
    game.base.turn = 23;
    game.stage = Stage::End;
    input.pioneer_pt = 420;
    input.settled = Some(200);
    for held in [0, 1] {
        input.tickets = Some(held);
        assert!(!game.progress_mut()?.restore_after_action(&data, 24, &input)?);
        let expected = if held == 0 {
            TicketEffect::Earlier
        } else {
            TicketEffect::Unchanged
        };
        assert_eq!(game.outing_ticket(80)?, expected);
    }
    // 行动本身已过线、设施还没升级，选哪边都只发一次券。
    input.pioneer_pt = 500;
    input.tickets = Some(0);
    assert!(!game.progress_mut()?.restore_after_action(&data, 24, &input)?);
    assert_eq!(game.outing_ticket(80)?, TicketEffect::Unchanged);
    Ok(())
}

#[test]
fn outing_buttons_settle_the_chosen_reward_before_the_next_island_training() -> Result<()> {
    let event: EventInput = serde_json::from_value(serde_json::json!({
        "event_id": 211075, "story_id": 400011111, "play_timing": 6, "support_card_id": 0,
        "remaining_events": 0, "last_command_id": 390, "choice_numbers": [1, 2]
    }))?;
    for held in [0, 1] {
        let (mut game, input) = outing_near_half_line(held)?;
        game.stage = Stage::End;
        game.outcome = TurnOutcome::Settled;
        game.friend.out_used[0] = true;
        let data = game.data.clone();
        assert!(!game.progress_mut()?.restore_after_action(&data, 17, &input)?);
        let source = EventSource {
            story: None,
            after_action: true,
        };
        let (buttons, searchable) = event.groups(&game, source, &mut Vec::new())?;
        assert!(searchable);
        // 前半线 200，首项费用 300。设施不变时，领取仍会用掉本次补券机会。
        for (index, expected) in [(0, (230, 200, 1)), (1, (150, 0, held))] {
            let mut branch = Effect::branch(&game, &buttons[index], 37)?;
            let state = branch.eval_state();
            assert_eq!((state.points, state.settled, state.tickets), expected);
            assert_eq!(state.facilities, input.facilities);
            if held == 1 {
                let mut rng = StdRng::seed_from_u64(19);
                assert!(branch.next());
                branch.run_stage(&RandomTrainer, &mut rng)?;
                assert!(branch.next());
                branch.apply_root_action(&Action::IslandTrain, &mut rng)?;
                assert!(branch.next());
                branch.run_stage(&RandomTrainer, &mut rng)?;
                assert_eq!(branch.eval_state().tickets, u8::from(index == 1));
            }
        }
    }
    Ok(())
}

#[test]
fn settled_line_without_a_built_facility_does_not_reissue_a_spent_ticket() -> Result<()> {
    let data = IslandData::load(testing::data_dir())?;
    let mut state = Construction::new(&data, 3)?;
    let mut input = costly_first_step();
    state.restore(&data, 17, &input, None)?;
    assert_eq!(state.view().settled, 200);
    state.record(17, 100, false)?;
    assert!(!state.end(17)?);
    assert!(!state.has_ticket());
    assert_eq!(state.built(), input.facilities);
    input.pioneer_pt = 510;
    assert!(state.restore(&data, 19, &input, None).is_err());
    input.facilities = [10120, 10220, 10300, 10400, 10500, 10620];
    state.restore(&data, 19, &input, None)?;
    assert_eq!(state.view().plan, [10620, 10120, 10220]);
    assert_eq!(state.view().settled, 500);
    let mut wrong = input.clone();
    wrong.active_plan[0] = entry(2, 10710, 10720);
    assert!(state.restore(&data, 19, &wrong, None).is_err());
    wrong.active_plan[0] = entry(2, 10111, 10120);
    assert!(state.restore(&data, 19, &wrong, None).is_err());
    input.active_plan[0].priority = 1;
    assert!(state.restore(&data, 19, &input, None).is_err());
    Ok(())
}

#[test]
fn after_action_needs_settled_when_the_half_line_cannot_pay_the_first_step() -> Result<()> {
    let mut root = test_game()?;
    root.use_taiwan_training()?;
    root.base.turn = 16;
    root.stage = Stage::End;
    root.outcome = TurnOutcome::Settled;
    let data = root.data.clone();
    let mut input = costly_first_step();
    assert!(root.progress_mut()?.restore_after_action(&data, 17, &input)?);
    assert_eq!(root.progress()?.view().settled, 0);
    for line in [0, 200] {
        input.settled = Some(line);
        let mut game = root.clone();
        assert!(!game.progress_mut()?.restore_after_action(&data, 17, &input)?);
        assert_eq!(game.progress()?.view().settled, line);
        let mut rng = StdRng::seed_from_u64(97);
        game.finish_online_event(&mut rng)?;
        assert_eq!(game.progress()?.built(), input.facilities);
        assert_eq!(game.progress()?.view().settled, 200);
        assert_eq!(game.progress()?.has_ticket(), line == 0);
        let rewarded = game.hints != root.hints
            || game.base.uma.five_status != root.base.uma.five_status
            || game.base.uma.skill_pt != root.base.uma.skill_pt;
        assert_eq!(rewarded, line == 0);
        let after = rng.clone();
        game.finish_online_event(&mut rng)?;
        assert_eq!(rng, after);
    }
    Ok(())
}

#[test]
fn after_action_checks_line_progress_and_facilities_together() -> Result<()> {
    let data = IslandData::load(testing::data_dir())?;
    let mut state = Construction::new(&data, 3)?;
    let mut input = costly_first_step();
    for line in [100, 500] {
        input.settled = Some(line);
        assert!(state.restore_after_action(&data, 17, &input).is_err());
    }
    input.settled = None;
    input.pioneer_pt = 199;
    assert!(!state.restore_after_action(&data, 17, &input)?);
    assert_eq!(state.view().settled, 0);
    input.pioneer_pt = 500;
    input.facilities[5] = 10620;
    assert!(state.restore_after_action(&data, 19, &input).is_err());
    input.facilities = [10120, 10220, 10300, 10400, 10500, 10620];
    assert!(!state.restore_after_action(&data, 19, &input)?);
    assert_eq!(state.view().settled, 500);
    input.settled = Some(200);
    assert!(state.restore_after_action(&data, 19, &input).is_err());
    Ok(())
}

#[test]
fn same_facilities_at_both_lines_are_ambiguous_only_once_both_are_reached() -> Result<()> {
    let data = IslandData::load(testing::data_dir())?;
    let mut period = Period::new(&data, 3, 5)?;
    // 用只剩一项升级的合成状态单独验证前缀判断。实际期初还需通过每期最多升一级的检查。
    let start = [10142, 10252, 10352, 10452, 10552, 10630];
    let plan = BuildPlan::ordered(&[10152])?.compile(&data, &start, period.window.target())?;
    let mut input = fixture(Some(5), [10152, 10252, 10352, 10452, 10552, 10630], 800);
    input.pioneer_pt = 799;
    assert!(!input.match_prefix(&mut period, plan, start, 59, true)?);
    assert_eq!(period.settled, 400);
    input.pioneer_pt = 800;
    assert!(input.match_prefix(&mut period, plan, start, 59, true)?);
    for line in [400, 800] {
        input.settled = Some(line);
        assert!(!input.match_prefix(&mut period, plan, start, 59, true)?);
        assert_eq!(period.settled, line);
    }
    Ok(())
}

#[test]
fn deferred_camp_settles_once_even_when_restarting_at_day_41() -> Result<()> {
    let data = IslandData::load(testing::data_dir())?;
    let mut state = Construction::new(&data, 3)?;
    let mut input = fixture(Some(4), [10132, 10220, 10310, 10410, 10500, 10630], 600);
    input.active_plan = vec![
        entry(1, 10132, 10142),
        entry(2, 10220, 10231),
        entry(3, 10310, 10320),
        entry(4, 10410, 10420),
        entry(5, 10500, 10510),
    ];
    input.pioneer_pt = 320;
    assert!(!state.restore_after_action(&data, 40, &input)?);
    assert_eq!(state.view().settled, 0);
    input.settled = Some(300);
    assert!(state.restore_after_action(&data, 40, &input).is_err());
    assert!(state.restore(&data, 40, &input, None).is_err());
    input.settled = Some(0);
    state.restore(&data, 40, &input, None)?;
    state.record(40, 80, false)?;
    assert!(!state.end(40)?);
    assert!(state.begin(41)?);
    input.facilities = [10142, 10231, 10310, 10410, 10500, 10630];
    input.pioneer_pt = 400;
    input.tickets = Some(1);
    input.settled = Some(300);
    let mut restored = Construction::new(&data, 3)?;
    restored.restore(&data, 41, &input, None)?;
    assert_eq!(state, restored);
    assert!(!restored.begin(41)?);
    Ok(())
}

#[test]
fn post_review_inventory_survives_camp_then_expires_at_ura() -> Result<()> {
    let data = IslandData::load(testing::data_dir())?;
    let mut state = Construction::new(&data, 0)?;
    let mut input = fixture(None, [10141, 10241, 10331, 10410, 10531, 10610], 0);
    input.tickets = None;
    assert!(state.restore(&data, 64, &input, None).is_err());
    input.tickets = Some(1);
    state.restore(&data, 64, &input, None)?;
    state.record(64, 0, false)?;
    state.end(64)?;
    state.begin(65)?;
    assert_eq!(state.view().tickets, 3);
    input.tickets = Some(2);
    state.restore(&data, 65, &input, None)?;
    state.begin(65)?;
    assert_eq!(state.view().tickets, 2);
    assert!(state.restore(&data, 73, &input, None).is_err());
    input.tickets = None;
    state.restore(&data, 73, &input, None)?;
    assert_eq!(state.view().tickets, 0);
    input.check_points[2].period = 2;
    assert!(state.restore(&data, 73, &input, None).is_err());
    Ok(())
}
