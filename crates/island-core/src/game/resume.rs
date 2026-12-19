//! 比较正常推进与从首期训练、首期及续期规划决策点开始的分支。

use anyhow::{Context, Result};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai::Config;
use umaai_core::Data;
use umaai_core::gamedata::{EventChoice, EventData};
use umasim::game::{Game, Trainer};
use umasim::search::FlatSearchGame;

use super::{Action, BuildPlan, IslandGame, Stage, StageOperation};
use crate::config::SCENARIO_CONFIG_FILE;
use crate::{IslandConfig, IslandData, IslandTrainer, build_game, testing};

fn start() -> Result<(IslandGame, IslandTrainer, StdRng)> {
    let dir = testing::data_dir();
    Data::init(&dir)?;
    let config = Config::load_from_data_root(&dir, None)?;
    let trainer = IslandTrainer::new(IslandConfig::load(dir.join(SCENARIO_CONFIG_FILE), None)?);
    let mut game = build_game(&config, IslandData::load(&dir)?.into())?;
    game.set_rule_master(config.sim.seed);
    Ok((game, trainer, StdRng::seed_from_u64(7)))
}

struct Branch {
    root: (i32, Stage),
    game: IslandGame,
    decision: StdRng,
}

// 只固定建设决策，其余行动和事件仍由同一个基策选择。
struct MatchingPlans(IslandTrainer);

impl Trainer<IslandGame> for MatchingPlans {
    fn select_action(&self, game: &IslandGame, actions: &[Action], rng: &mut StdRng) -> Result<usize> {
        assert_eq!(actions, game.list_actions()?.as_slice());
        if game.stage != Stage::Plan {
            return self.0.select_action(game, actions, rng);
        }
        let state = game.eval_state();
        let window = state.window.context("缺少建设窗口")?;
        let plan = BuildPlan::greedy(
            &game.data,
            &state.facilities,
            window.half(),
            window.target(),
            &game.planning,
        )?;
        if game.rollout_fast_plan {
            assert_eq!(actions, [Action::Plan(plan)]);
        } else {
            assert!(actions.len() > 1);
        }
        actions
            .iter()
            .position(|a| *a == Action::Plan(plan))
            .context("缺少快速计划")
    }

    fn select_choice(&self, game: &IslandGame, choices: &[Vec<EventChoice>], rng: &mut StdRng) -> Result<usize> {
        self.0.select_choice(game, choices, rng)
    }

    fn select_event_choice(
        &self,
        game: &IslandGame,
        event: &EventData,
        choices: &[Vec<EventChoice>],
        rng: &mut StdRng,
    ) -> Result<usize> {
        self.0.select_event_choice(game, event, choices, rng)
    }
}

fn comparable(branch: &IslandGame) -> IslandGame {
    assert!(branch.rollout_fast_plan);
    let mut copy = branch.clone();
    copy.rollout_fast_plan = false;
    copy
}

#[test]
fn resumed_roots_match_every_stage_through_turn_78() -> Result<()> {
    let (mut game, trainer, mut decision) = start()?;
    let trainer = MatchingPlans(trainer);
    let roots = [
        (1, Stage::Train),
        (2, Stage::Train),
        (3, Stage::Plan),
        (3, Stage::Train),
        (12, Stage::Plan),
    ];
    let mut branches: Vec<Branch> = Vec::new();
    let mut submissions = Vec::new();
    let mut reviews = Vec::new();
    let mut actions_taken = 0;
    loop {
        let turn = game.turn() + 1;
        let at = (turn, game.stage);
        for branch in &mut branches {
            branch.game.run_stage(&trainer, &mut branch.decision)?;
        }
        if roots.contains(&at) {
            let mut rng = decision.clone();
            let actions = game.list_actions()?;
            let index = trainer.select_action(&game, &actions, &mut rng)?;
            let action = actions.get(index).context("训练员未选择合法根动作")?;
            let mut fork = game.fork_for_rollout(game.rule_master().context("缺少规则主种子")?);
            fork.apply_root_action(action, &mut rng)?;
            fork.finish_root_stage(action, &IslandGame::default_rollout_trainer(), &mut rng)?;
            branches.push(Branch {
                root: at,
                game: fork,
                decision: rng,
            });
        }

        game.run_stage(&trainer, &mut decision)?;
        match game.stage {
            Stage::Plan => {
                let state = game.view().construction.context("提交后缺少建设状态")?;
                assert!(!state.plan.is_empty(), "T{turn} 未提交建设计划");
                submissions.push((turn, actions_taken));
            }
            Stage::Train => {
                actions_taken += 1;
                assert_eq!(actions_taken, turn, "T{turn} 漏掉或重复执行行动");
            }
            Stage::Review => {
                let state = game.view().construction.context("评价后缺少建设状态")?;
                let (period, _) = state.last_result.context("评价未结算")?;
                reviews.push((turn, period));
                if period == 5 {
                    assert_eq!(state.budget, 0);
                }
            }
            _ => {}
        }
        for branch in &branches {
            assert_eq!(
                comparable(&branch.game),
                game,
                "从 {:?} 续跑，执行 {at:?} 后不同",
                branch.root
            );
            assert_eq!(branch.decision, decision);
        }
        let more = game.next();
        for branch in &mut branches {
            assert_eq!(branch.game.next(), more, "分支 {:?} 终止时点不同", branch.root);
            assert_eq!(
                comparable(&branch.game),
                game,
                "从 {:?} 续跑，离开 {at:?} 后不同",
                branch.root
            );
        }
        if !more {
            break;
        }
        assert_ne!((game.turn() + 1, game.stage), at, "阶段未推进");
    }
    assert_eq!(branches.iter().map(|b| b.root).collect::<Vec<_>>(), roots);
    assert_eq!(submissions, [(3, 2), (12, 12), (24, 24), (36, 36), (48, 48)]);
    assert_eq!(reviews, [(12, 1), (24, 2), (36, 3), (48, 4), (60, 5)]);
    assert_eq!((actions_taken, game.turn() + 1, game.stage), (78, 78, Stage::End));
    Ok(())
}

#[test]
fn greedy_plan_still_checks_the_trainers_selection() -> Result<()> {
    struct Outside;
    impl Trainer<IslandGame> for Outside {
        fn select_action(&self, game: &IslandGame, actions: &[Action], _: &mut StdRng) -> Result<usize> {
            assert!(matches!(actions, [Action::Plan(_)]));
            assert_eq!(actions, game.list_actions()?.as_slice());
            Ok(actions.len())
        }

        fn select_choice(&self, _: &IslandGame, _: &[Vec<EventChoice>], _: &mut StdRng) -> Result<usize> {
            Ok(0)
        }
    }

    let (mut game, trainer, mut decision) = start()?;
    while game.stage != Stage::Plan {
        game.run_stage(&trainer, &mut decision)?;
        assert!(game.next());
    }
    let mut branch = game.fork_for_rollout(42);
    let before = branch.clone();
    let initial = decision.clone();
    let mut operations = Vec::new();
    let error = branch
        .profile_stage(&Outside, &mut decision, |op, _| operations.push(op))
        .unwrap_err();
    assert!(error.to_string().contains("训练员返回的动作下标越界"));
    assert_eq!(operations, [StageOperation::ListActions, StageOperation::SelectAction]);
    assert_eq!(branch, before);
    assert_eq!(decision, initial);
    Ok(())
}

#[test]
fn invalid_and_repeated_plans_leave_the_whole_game_unchanged() -> Result<()> {
    let (mut game, trainer, mut decision) = start()?;
    while game.stage != Stage::Plan {
        assert!(game.turn() < 3, "未进入首期规划");
        game.run_stage(&trainer, &mut decision)?;
        assert!(game.next());
    }
    assert_eq!(game.turn() + 1, 3);
    let before = game.clone();
    assert!(game.plan_preview(&BuildPlan::ordered(&[10120])?).is_err());
    assert_eq!(game, before);
    for invalid in [Action::Plan(BuildPlan::ordered(&[10120])?), Action::Rest] {
        assert!(game.apply_root_action(&invalid, &mut decision).is_err());
        assert_eq!(game, before);
    }

    let actions = game.list_actions()?;
    let submit = actions.first().context("首期缺少建设计划")?;
    assert!(matches!(submit, Action::Plan(_)));
    game.apply_root_action(submit, &mut decision)?;
    let committed = game.clone();
    assert!(game.apply_root_action(submit, &mut decision).is_err());
    assert_eq!(game, committed);
    assert!(game.next());
    assert_eq!((game.turn() + 1, game.stage), (3, Stage::Train));
    let training = game.clone();
    assert!(game.apply_root_action(submit, &mut decision).is_err());
    assert_eq!(game, training);
    Ok(())
}

#[test]
fn ura_races_reserve_their_turns_and_reject_other_actions() -> Result<()> {
    let (mut game, trainer, mut decision) = start()?;
    let mut races = Vec::new();
    let mut trainings = Vec::new();
    loop {
        let t = game.turn() + 1;
        if t >= 73 && game.stage == Stage::Train {
            let actions = game.list_actions()?;
            let before = game.clone();
            if matches!(t, 74 | 76 | 78) {
                assert_eq!(actions, [Action::FinalRace]);
                assert!(game.apply_root_action(&Action::Train(0), &mut decision).is_err());
                assert!(game.apply_root_action(&Action::Rest, &mut decision).is_err());
                races.push(t);
            } else {
                let n = actions.iter().filter(|a| matches!(a, Action::Train(_))).count();
                assert_eq!(n, 5);
                assert!(!actions.contains(&Action::FinalRace));
                assert!(game.apply_root_action(&Action::FinalRace, &mut decision).is_err());
                trainings.push(t);
            }
            assert_eq!(game, before);
        }
        game.run_stage(&trainer, &mut decision)?;
        if !game.next() {
            break;
        }
    }
    assert_eq!(races, [74, 76, 78]);
    assert_eq!(trainings, [73, 75, 77]);
    Ok(())
}

#[test]
fn review_caps_vital_and_does_not_pay_twice() -> Result<()> {
    let (mut game, trainer, mut decision) = start()?;
    while game.stage != Stage::Review {
        if game.stage == Stage::Train {
            let t = game.day()?;
            game.record_action(t, if t < 3 { 0 } else { 60 }, false)?;
        } else {
            game.run_stage(&trainer, &mut decision)?;
        }
        assert!(game.next());
    }
    assert_eq!(game.turn() + 1, 12);
    assert_eq!(game.view().construction.context("缺少评价状态")?.points, 600);
    let max = game.uma().max_vital;
    game.uma_mut().vital = max - 3;
    game.run_stage(&trainer, &mut decision)?;
    assert_eq!(game.uma().vital, max);
    let paid = game.clone();
    assert!(game.run_stage(&trainer, &mut decision).is_err());
    assert_eq!(game, paid);
    Ok(())
}

#[test]
fn controller_can_branch_inside_the_decision_callback() -> Result<()> {
    struct Probe;
    impl Trainer<IslandGame> for Probe {
        fn select_action(&self, game: &IslandGame, actions: &[Action], rng: &mut StdRng) -> Result<usize> {
            let action = actions.first().context("没有合法动作")?;
            let mut fork = game.fork_for_rollout(game.rule_master().context("缺少规则种子")?);
            assert_eq!(comparable(&fork), *game);
            let mut next = rng.clone();
            fork.apply_root_action(action, &mut next)?;
            assert!(fork.next());
            fork.run_stage(&IslandGame::default_rollout_trainer(), &mut next)?;
            Ok(0)
        }

        fn select_choice(
            &self,
            _: &IslandGame,
            _: &[Vec<umaai_core::gamedata::EventChoice>],
            _: &mut StdRng,
        ) -> Result<usize> {
            Ok(0)
        }
    }

    let (mut game, _, mut rng) = start()?;
    let mut roots = Vec::new();
    while game.day()? <= 3 {
        if matches!(game.stage, Stage::Plan | Stage::Train) {
            roots.push((game.day()?, game.stage));
        }
        game.run_stage(&Probe, &mut rng)?;
        if game.stage == Stage::Begin {
            let revealed = game.clone();
            game.run_stage(&Probe, &mut rng)?;
            assert_eq!(game, revealed);
        }
        assert!(game.next());
    }
    assert_eq!(
        roots,
        [
            (1, Stage::Train),
            (2, Stage::Train),
            (3, Stage::Plan),
            (3, Stage::Train)
        ]
    );
    Ok(())
}

#[test]
fn island_limits_include_inheritance_once() -> Result<()> {
    let (game, _, _) = start()?;
    assert_eq!(game.uma().five_status_limit, [2579, 2215, 2200, 2000, 1400]);
    Ok(())
}
