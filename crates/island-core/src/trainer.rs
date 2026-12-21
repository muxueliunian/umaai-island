//! 主局与推演共用的确定性基策。只比较宿主传入的合法候选，平分保持原顺序。

use anyhow::{Result, ensure};
use rand::rngs::StdRng;
use umaai_core::gamedata::{EventChoice, EventData};
use umasim::game::Trainer;

use crate::IslandConfig;
use crate::game::{Action, IslandGame};
use crate::value::IslandValue;

/// 按预期收益选择行动和事件的无人岛训练员。决策不读取任何随机流。
#[derive(Clone, Default, PartialEq)]
pub struct IslandTrainer {
    value: IslandValue,
}

impl IslandTrainer {
    /// 使用剧本配置中的基策权重，游戏机制由当前局面提供。
    pub fn new(config: IslandConfig) -> Self {
        Self {
            value: IslandValue::new(config.trainer),
        }
    }
}

fn best(count: usize, mut score: impl FnMut(usize) -> Result<f64>) -> Result<usize> {
    ensure!(count > 0, "没有合法候选");
    let mut index = 0;
    let mut highest = score(0)?;
    for i in 1..count {
        let current = score(i)?;
        if current > highest + 1e-8 {
            index = i;
            highest = current;
        }
    }
    Ok(index)
}

impl Trainer<IslandGame> for IslandTrainer {
    fn select_action(&self, game: &IslandGame, actions: &[Action], _: &mut StdRng) -> Result<usize> {
        ensure!(!actions.is_empty(), "没有合法候选");
        if actions.len() == 1 {
            return Ok(0);
        }
        let state = game.eval_state();
        if state.window.is_none() && state.fans.is_none() {
            // 通用帧没有建设信息，维持样例入口的合法候选输出，不推测剧本状态。
            return Ok(0);
        }
        let board = self.value.action_board(game)?;
        if board.ticket_due()
            && let Some(index) = actions.iter().position(|action| *action == Action::IslandTrain)
        {
            return Ok(index);
        }
        best(actions.len(), |i| board.action(&actions[i]))
    }

    fn select_choice(&self, game: &IslandGame, choices: &[Vec<EventChoice>], rng: &mut StdRng) -> Result<usize> {
        let event = EventData {
            choices: choices.to_vec(),
            ..Default::default()
        };
        self.select_event_choice(game, &event, choices, rng)
    }

    fn select_event_choice(
        &self,
        game: &IslandGame,
        event: &EventData,
        choices: &[Vec<EventChoice>],
        _: &mut StdRng,
    ) -> Result<usize> {
        ensure!(event.choices.len() == choices.len(), "事件与选项数量不一致");
        best(choices.len(), |i| self.value.score_event_choice(game, event, i))
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Context;
    use rand::SeedableRng;
    use umaai::Config;
    use umaai_core::gamedata::ActionValue;
    use umaai_core::{Data, Ill};
    use umasim::game::Game;
    use umasim::trainer::RandomTrainer;

    use super::*;
    use crate::game::{test_game, test_race_panel};
    use crate::{IslandData, Stage, build_game, testing};

    fn panel() -> Result<IslandGame> {
        let mut game = test_game()?;
        game.run_stage(&IslandTrainer::default(), &mut StdRng::seed_from_u64(1))?;
        assert!(game.next());
        assert_eq!(game.stage(), Stage::Train.into());
        Ok(game)
    }

    fn choose(game: &IslandGame, actions: &[Action]) -> Result<Action> {
        let mut rng = StdRng::seed_from_u64(11);
        let before = rng.clone();
        let index = IslandTrainer::default().select_action(game, actions, &mut rng)?;
        assert_eq!(rng, before);
        Ok(actions[index].clone())
    }

    #[test]
    fn low_vital_and_illness_favor_recovery() -> Result<()> {
        let mut game = panel()?;
        game.uma.vital = 4;
        game.uma.motivation = 5;
        assert_eq!(choose(&game, &game.list_actions()?)?, Action::Rest);
        game.uma.flags.ill = Ill::BAD_TRAINER;
        game.uma.flags.bad_trainer = true;
        assert_eq!(choose(&game, &game.list_actions()?)?, Action::Clinic);
        Ok(())
    }

    #[test]
    fn shining_training_wins_even_when_reordered() -> Result<()> {
        let mut game = panel()?;
        // 体力高于 90 储备阈值时满体消耗边际较低，确保对比聚焦彩圈本身收益与排序无关性。
        game.uma.max_vital = 120;
        game.uma.vital = 120;
        game.uma.motivation = 5;
        let slot = game
            .deck()
            .iter()
            .position(|card| (1..5).contains(&card.card_type))
            .context("缺少非速度支援卡")?;
        let axis = game.deck()[slot].card_type as usize;
        game.persons_mut()[slot].friendship = 100;
        game.deck[slot].friendship = 100;
        game.distribution = vec![vec![]; 5];
        game.distribution[axis] = vec![slot as i32, 0, 4];
        assert_eq!(game.shining_count(axis), 1);
        let before = game.clone();
        let mut actions = (0..5).map(Action::Train).collect::<Vec<_>>();
        assert_eq!(choose(&game, &actions)?, Action::Train(axis as u8));
        actions.reverse();
        assert_eq!(choose(&game, &actions)?, Action::Train(axis as u8));
        assert_eq!(game, before);
        Ok(())
    }

    #[test]
    fn ticket_on_last_available_day_is_spent() -> Result<()> {
        let mut game = test_game()?;
        let mut rng = StdRng::seed_from_u64(19);
        let trainer = IslandTrainer::default();
        while game.turn() != 71 || game.stage() != Stage::Train.into() {
            if game.stage() == Stage::Train.into() && (64..71).contains(&game.turn()) {
                let mut actions = game.list_actions()?;
                actions.retain(|a| *a != Action::IslandTrain);
                let picked = trainer.select_action(&game, &actions, &mut rng)?;
                game.apply_decision(&actions[picked])?;
            } else {
                game.run_stage(&trainer, &mut rng)?;
            }
            assert!(game.next(), "T{} 提前结束", game.turn() + 1);
        }
        assert_eq!(choose(&game, &game.list_actions()?)?, Action::IslandTrain);
        Ok(())
    }

    #[test]
    fn late_tickets_follow_default_and_skipped_goal_branches() -> Result<()> {
        // 高库存价值使非强制场景主动留券，区分过期保护与普通收益排序。
        let mut config = IslandConfig::default();
        config.trainer.ticket_weight = 1_000_000.0;
        let trainer = IslandTrainer::new(config);
        let mut rng = StdRng::seed_from_u64(23);
        let initial = rng.clone();
        let actions = [Action::Rest, Action::IslandTrain];
        // 106201 默认 T70、T72 参赛，余下只有 T71。108101 跳过 T69 后改在 T71 参赛，仍有 T70、T72。
        for (uma, expected) in [(106201, 1), (108101, 0)] {
            let mut game = test_race_panel(uma, 69)?;
            if uma == 108101 {
                game.set_target_branch(69, None)?;
            }
            let before = game.clone();
            let legal = game.list_actions()?;
            assert!(actions.iter().all(|a| legal.contains(a)));
            assert_eq!(game.eval_state().tickets, 2);
            let board = trainer.value.action_board(&game)?;
            assert!(board.action(&Action::Rest)? > board.action(&Action::IslandTrain)?);
            assert_eq!(trainer.select_action(&game, &actions, &mut rng)?, expected);
            assert_eq!(game, before);
            assert_eq!(rng, initial);
        }
        Ok(())
    }

    #[test]
    fn event_expectation_respects_weights_and_limits_without_drawing() -> Result<()> {
        let mut game = panel()?;
        game.uma.five_status[0] = game.uma.five_status_limit[0];
        let before = game.clone();
        let row = |prob, speed, pt| EventChoice {
            prob,
            value: ActionValue {
                status_pt: [speed, 0, 0, 0, 0, pt],
                ..Default::default()
            },
            ..Default::default()
        };
        let event = EventData {
            player_select: true,
            choices: vec![vec![row(100, 500, 15)], vec![row(10, 0, 0), row(90, 0, 20)]],
            ..Default::default()
        };
        let mut rng = StdRng::seed_from_u64(43);
        let initial = rng.clone();
        let trainer = IslandTrainer::default();
        let value = &trainer.value;
        assert!(value.score_state(&game)?.is_finite());
        assert!(value.score_event_choice(&game, &event, 2).is_err());
        assert_eq!(trainer.select_event_choice(&game, &event, &event.choices, &mut rng)?, 1);
        assert_eq!(trainer.select_choice(&game, &event.choices, &mut rng)?, 1);
        assert_eq!(rng, initial);
        assert_eq!(game, before);
        Ok(())
    }

    #[test]
    fn status_pt_hints_and_failure_penalty_use_separate_margins() -> Result<()> {
        let mut game = panel()?;
        let weights = crate::config::IslandTrainerConfig::default();
        let value = IslandValue::new(weights);
        let before = value.score_state(&game)?;
        game.uma.skill_pt += 1;
        let per_pt = value.score_state(&game)? - before;
        game.uma.total_hints += 1;
        let expected = per_pt * f64::from(Data::get()?.consts.hint_pt_rate) * weights.hint_weight;
        assert!((value.score_state(&game)? - before - per_pt - expected).abs() < 1e-8);
        game.uma.vital = 20;
        let action = Action::Train(0);
        let rate = f64::from(game.training_preview(&action)?.failure_rate) / 100.0;
        assert!(rate > 0.0);
        let neutral = IslandValue::new(crate::config::IslandTrainerConfig {
            failure_penalty: 0.0,
            ..weights
        });
        let difference = neutral.score_action(&game, &action)? - value.score_action(&game, &action)?;
        assert!(difference >= rate * weights.failure_penalty - 1e-8);
        Ok(())
    }

    #[test]
    fn early_house_is_valued_before_the_same_final_facilities() -> Result<()> {
        let mut game = panel()?;
        let mut rng = StdRng::seed_from_u64(12);
        while game.stage() != Stage::Plan.into() {
            game.run_stage(&IslandTrainer::default(), &mut rng)?;
            assert!(game.next());
        }
        let before = game.clone();
        let early = Action::Plan(crate::BuildPlan::ordered(&[10610, 10110, 10210])?);
        let equivalent = Action::Plan(crate::BuildPlan::ordered(&[10610, 10210, 10110])?);
        let late = Action::Plan(crate::BuildPlan::ordered(&[10110, 10210, 10610])?);
        let value = IslandValue::default();
        assert_eq!(
            value.score_action(&game, &early)?,
            value.score_action(&game, &equivalent)?
        );
        assert!(value.score_action(&game, &early)? > value.score_action(&game, &late)?);
        assert_eq!(choose(&game, &[late, early.clone()])?, early);
        assert_eq!(game, before);
        Ok(())
    }

    // 旧策略只用于配对对照。首项建设、五训轮转、首项事件。
    struct Rotation(Vec<usize>);

    impl Trainer<IslandGame> for Rotation {
        fn select_action(&self, game: &IslandGame, actions: &[Action], _: &mut StdRng) -> Result<usize> {
            let train = self.0[game.turn() as usize % self.0.len()];
            Ok(actions
                .iter()
                .position(|a| matches!(a, Action::Train(i) if usize::from(*i) == train))
                .unwrap_or(0))
        }

        fn select_choice(&self, _: &IslandGame, _: &[Vec<EventChoice>], _: &mut StdRng) -> Result<usize> {
            Ok(0)
        }
    }

    fn simulate(start: &IslandGame, trainer: &impl Trainer<IslandGame>, seed: u64) -> Result<(i32, bool)> {
        let mut game = start.clone();
        game.set_rule_master(seed);
        game.run_full_game(trainer, &mut StdRng::seed_from_u64(seed))?;
        Ok((game.uma().calc_score()?, game.career_failed()))
    }

    #[test]
    fn ten_paired_careers_outscore_random_and_rotation() -> Result<()> {
        fn parallel<T: Clone + Send + Sync>() {}
        parallel::<IslandTrainer>();
        let dir = testing::data_dir();
        Data::init(&dir)?;
        let cfg = Config::load_from_data_root(&dir, None)?;
        let mut start = build_game(&cfg, IslandData::load(&dir)?.into())?;
        let config = IslandConfig::load(dir.join("island_config.toml"), None)?;
        start.configure(&config)?;
        let rotation = Rotation(config.sample_order.clone());
        let trainer = IslandTrainer::new(config);
        let mut totals = [0; 3];
        for seed in 1..=10 {
            let (score, failed) = simulate(&start, &trainer, seed)?;
            assert!(!failed, "基策育成失败，种子 {seed}");
            totals[0] += score;
            totals[1] += simulate(&start, &RandomTrainer, seed)?.0;
            totals[2] += simulate(&start, &rotation, seed)?.0;
        }
        let means = totals.map(|score| f64::from(score) / 10.0);
        eprintln!("种子 1–10 基策、随机、轮训的平均评分 {means:?}");
        assert!(means[0] >= 47_800.0, "{means:?}");
        assert!(means[0] > means[1].max(means[2]) * 1.1, "{means:?}");
        Ok(())
    }
}
