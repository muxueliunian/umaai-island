//! 复播 2026-12-17 的 78 张行动面板。主页启用位与最终可执行的指令分别核对。

use anyhow::{Context, Result};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Deserialize;
use umasim::game::{FriendOutState, Game};
use umasim::search::FlatSearchGame;
use umasim::trainer::RandomTrainer;

use super::{GAINS, SPENT, game_for_replay, plan, tickets};
use crate::game::{Action, BuildPlan, HomeCommands, IslandGame, Stage};

// home_info 中 is_enable=1 的指令。普通面板 390 常开，包括尚未解锁和已用完五段的回合。
fn enabled_ids(t: u8) -> Vec<u16> {
    let mut ids = match t {
        12 | 23 | 31 | 34 | 38 | 44 | 54 | 57 | 69 | 70 | 74 | 76 | 78 => vec![401],
        37 | 39 | 40 | 61..=64 => vec![3601, 3602, 3603, 3604, 3605, 3606, 401],
        73 | 75 | 77 => vec![3601, 3602, 3603, 3604, 3605, 3606],
        1..=11 => vec![101, 105, 102, 103, 106, 301, 390, 701],
        _ => vec![101, 105, 102, 103, 106, 301, 390, 401, 701],
    };
    // 本局 45 张启用 3101 的面板恰好都是持券面板，其中七张是目标赛。
    if tickets(t).is_some_and(|n| n > 0) {
        ids.push(3101);
    }
    ids
}

// 按实录分组，逐个列出预期指令。T13 比赛入口已启用，出道获胜后没有可报赛事。
fn expected_ids(t: u8) -> &'static [u16] {
    match t {
        1..=6 | 8..=10 => &[101, 102, 103, 105, 106, 301, 701],
        7 | 11 | 13 => &[101, 102, 103, 105, 106, 301, 701, 3101],
        12 | 23 | 31 | 34 | 38 | 44 | 54 | 57 | 69 | 70 | 74 | 76 | 78 => &[401],
        14..=19 | 71 => &[101, 102, 103, 105, 106, 301, 401, 701, 3101],
        20..=22 | 29 | 32 | 33 | 35 | 36 | 41..=43 | 45..=51 | 53 | 55 | 56 | 58..=60 | 65..=68 => {
            &[101, 102, 103, 105, 106, 301, 390, 401, 701, 3101]
        }
        24..=28 | 30 | 52 => &[101, 102, 103, 105, 106, 301, 390, 401, 701],
        37 | 39 | 40 | 61..=64 => &[401, 3601, 3602, 3603, 3604, 3605, 3606],
        72 => &[101, 102, 103, 105, 106, 301, 401, 701],
        73 | 75 | 77 => &[3601, 3602, 3603, 3604, 3605, 3606],
        _ => unreachable!("缺少 T{t} 面板"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RacePanel {
    day: u8,
    fans: u32,
    // 仅保留可能自选的 T14–72 的 race_condition_array。天气候选本身不保证报名资格。
    programs: Vec<u32>,
}

fn check_panel(game: &mut IslandGame, panel: &RacePanel, rng: &mut StdRng) -> Result<()> {
    let t = game.day()?;
    assert_eq!(t, panel.day);
    game.set_fan_count(t, panel.fans)?;
    // T7 首遇，T20 面板起 is_outing=1。第五段结束后依然为 1。
    game.friend.out_state = match t {
        1..=7 => FriendOutState::UnClicked,
        8..=19 => FriendOutState::BeforeUnlock,
        _ => FriendOutState::AfterUnlock,
    };
    game.friend
        .out_used
        .copy_from_slice(&[32, 41, 46, 55, 68].map(|day| day < t));
    if matches!(t, 37 | 61) {
        let mut sick = game.clone();
        sick.uma_mut().flags.ill = umaai_core::Ill::UNKNOWN;
        assert!(!sick.list_actions()?.contains(&Action::Clinic));
        assert!(sick.apply_root_action(&Action::Clinic, &mut rng.clone()).is_err());
    }
    let enabled = enabled_ids(t);
    if t == 12 {
        // 额外制造禁用冲突，不能在目标赛改选主页仍启用的 3101。
        let mut blocked = game.clone();
        blocked.set_home_commands(t, HomeCommands::new(&enabled, &[401], None))?;
        assert!(blocked.list_actions().is_err());
    }
    game.set_home_commands(t, HomeCommands::new(&enabled, &[], None))?;
    let expected = expected_ids(t);
    let mut actual = Vec::new();
    for action in game.list_actions()? {
        let mut fork = game.fork_for_rollout(100 + u64::from(t));
        if action == Action::Race {
            // 本局没有实选自选赛。先验证缺清单时不能报名，再在分支上显式提供测试清单。
            let pending = fork.clone();
            assert!(fork.apply_root_action(&action, &mut rng.clone()).is_err());
            assert_eq!(fork, pending);
            let offered: Vec<_> = fork
                .optional_races()?
                .iter()
                .map(|p| p.id)
                .filter(|id| panel.programs.contains(id))
                .collect();
            assert!(!offered.is_empty(), "T{t} 实录缺少日历候选");
            fork.set_race_entries(t, &offered)?;
        }
        fork.apply_root_action(&action, &mut rng.clone())?;
        let id = action.command_id(t)?.context("行动面板混入建设计划")?;
        if id == 401 {
            let race = match t {
                74 | 76 | 78 => Action::FinalRace,
                _ if expected == [401] => Action::TargetRace,
                _ => Action::Race,
            };
            assert_eq!(action, race, "T{t} 比赛类别");
        }
        actual.push(id);
    }
    actual.sort_unstable();
    assert_eq!(actual, expected, "T{t}，主页启用指令 {enabled:?}");
    if t == 12 {
        let before = game.clone();
        assert!(game.apply_root_action(&Action::IslandTrain, rng).is_err());
        assert_eq!(*game, before, "目标赛拒绝岛训练后局面应保持原样");
    }
    Ok(())
}

#[test]
fn replay_all_home_commands_through_the_last_ura_race() -> Result<()> {
    let mut game = game_for_replay()?;
    game.use_taiwan_training()?;
    let path = crate::testing::repo_root().join("tests/fixtures/race_panels.json");
    let races: Vec<RacePanel> = serde_json::from_slice(&std::fs::read(path)?)?;
    assert_eq!(races.len(), 78);
    let mut rng = StdRng::seed_from_u64(7);
    let mut panels = 0;
    loop {
        let t = game.day()?;
        match game.stage {
            Stage::Plan => {
                let targets = plan(if t == 3 { t } else { t + 1 });
                let action = Action::Plan(BuildPlan::ordered(targets)?);
                let plans = game.list_actions()?;
                assert_eq!(plans.len(), [180, 180, 768, 240, 480][usize::from(t / 12)], "T{t}");
                assert!(plans.contains(&action), "T{t} 实录计划缺失");
                game.apply_root_action(&action, &mut rng)?;
            }
            Stage::Train => {
                panels += 1;
                assert_eq!(t, panels);
                let i = usize::from(t - 1);
                check_panel(&mut game, &races[i], &mut rng)?;
                let gain = if t <= 60 { GAINS[i / 12][i % 12] } else { 0 };
                game.record_turn(t, gain, SPENT.contains(&t))?;
            }
            _ => game.run_fixture_stage(&RandomTrainer, &mut rng)?,
        }
        if !game.next() {
            break;
        }
    }
    assert_eq!(panels, 78);
    Ok(())
}
