//! 从静态资源独立建局，逐日检查实际行动与决赛结果。

use std::cell::RefCell;
use std::sync::Arc;

use anyhow::{Context, Result};
use island_core::{Action, IslandConfig, IslandData, IslandGame, IslandTrainer, RaceGoal, Stage, build_game, testing};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai::Config;
use umaai_core::Data;
use umaai_core::gamedata::EventChoice;
use umasim::game::{Game, Trainer};

// 沿用样例训练员的建设、轮转训练与剧情选择，持券且可用时优先执行岛训练。
struct TrainingRun {
    sample: IslandTrainer,
    commands: RefCell<Vec<u16>>,
}

impl Trainer<IslandGame> for TrainingRun {
    fn select_action(&self, game: &IslandGame, actions: &[Action], rng: &mut StdRng) -> Result<usize> {
        let index = match actions.iter().position(|a| *a == Action::IslandTrain) {
            Some(index) => index,
            None => self.sample.select_action(game, actions, rng)?,
        };
        if let Some(id) = actions[index].command_id((game.turn() + 1).try_into()?)? {
            let mut commands = self.commands.borrow_mut();
            assert_eq!(commands.len(), game.turn() as usize);
            commands.push(id);
        }
        Ok(index)
    }

    fn select_choice(&self, game: &IslandGame, choices: &[Vec<EventChoice>], rng: &mut StdRng) -> Result<usize> {
        self.sample.select_choice(game, choices, rng)
    }
}

fn run(cfg: &Config, data: Arc<IslandData>, deck_id: u8) -> Result<()> {
    let mut game = build_game(cfg, data)?;
    let island = IslandConfig::load(testing::data_dir().join("island_config.toml"), None)?;
    game.configure(&island)?;
    game.set_rule_master(cfg.sim.seed);
    assert_eq!(game.view().construction.context("开局建设")?.deck_id, deck_id);
    assert_eq!(game.friend.card_id.is_some(), deck_id != 0);
    assert_eq!(game.deck().len(), 6);
    for (slot, card) in game.deck().iter().enumerate() {
        assert_ne!(card.data.chara_id, cfg.sim.uma / 100);
        assert!(
            game.deck()[..slot]
                .iter()
                .all(|c| c.data.chara_id != card.data.chara_id)
        );
    }
    let trainer = TrainingRun {
        sample: IslandTrainer::new(island),
        commands: RefCell::default(),
    };
    game.run_full_game(&trainer, &mut StdRng::seed_from_u64(cfg.sim.seed))
        .with_context(|| format!("卡组 {:?} T{} {:?}", cfg.sim.cards, game.turn() + 1, game.stage()))?;
    assert_eq!(game.career_failure(), None, "{:?}", cfg.sim.cards);
    assert_eq!((game.turn() + 1, game.stage()), (78, Stage::End.into()));
    let commands = trainer.commands.into_inner();
    assert_eq!(commands.len(), 78);
    assert!(commands.iter().any(|id| (101..=106).contains(id)));
    assert!(commands[36..40].iter().any(|id| (3601..=3605).contains(id)));
    assert!(commands.contains(&3101));
    let finals: Vec<_> = game
        .race_history()
        .iter()
        .filter(|r| r.day >= 73)
        .map(|r| (r.day, r.rank, r.goal))
        .collect();
    assert_eq!(finals, [74, 76, 78].map(|day| (day, 1, RaceGoal::Met)));
    assert!(game.hints().level(21036, 1) > 0 || game.hints().level(21036, 2) > 0);
    assert!(game.unresolved_events.is_empty());
    Ok(())
}

fn inputs() -> Result<(Config, Arc<IslandData>)> {
    let dir = testing::data_dir();
    Data::init(&dir)?;
    Ok((Config::load_from_data_root(&dir, None)?, IslandData::load(&dir)?.into()))
}

#[test]
fn japanese_default_deck_finishes_turn_78() -> Result<()> {
    let (cfg, data) = inputs()?;
    run(&cfg, data, 3)
}

#[test]
fn no_tucker_uses_budget_zero_through_turn_78() -> Result<()> {
    let (mut cfg, data) = inputs()?;
    cfg.sim.cards = vec![302424, 302464, 302484, 302564, 302604, 302644];
    run(&cfg, data, 0)
}

#[test]
fn multiple_friends_and_conditional_effects_finish_turn_78() -> Result<()> {
    let (mut cfg, data) = inputs()?;
    for cards in [
        [30148, 30160, 30188, 30094, 30083, 30207],
        [30086, 30091, 30108, 30112, 30107, 30123],
    ] {
        cfg.sim.cards = cards.map(|id| id * 10 + 4).to_vec();
        run(&cfg, data.clone(), 0)?;
    }
    Ok(())
}

#[test]
fn every_support_card_finishes_turn_78_in_a_full_deck() -> Result<()> {
    let (mut cfg, data) = inputs()?;
    let mut cards: Vec<_> = Data::get()?.card.values().map(|c| (c.chara_id, c.card_id)).collect();
    assert!(cards.len() >= 563);
    // 按角色排序后轮流发牌，同一角色的不同卡分到不同局。末组不足六张时从头补齐。
    cards.sort_unstable();
    let groups = cards.len().div_ceil(6);
    for group in 0..groups {
        let deck = std::array::from_fn::<_, 6, _>(|slot| cards[(group + slot * groups) % cards.len()]);
        cfg.sim.uma = if deck.iter().any(|c| c.0 == 1001) {
            102902
        } else {
            100101
        };
        cfg.sim.cards = deck.map(|(_, id)| id * 10 + 4).to_vec();
        cfg.sim.seed = 42 + group as u64;
        let budget = if cfg.sim.cards.contains(&302574) {
            3
        } else if cfg.sim.cards.contains(&101284) {
            1
        } else {
            0
        };
        run(&cfg, data.clone(), budget)?;
    }
    Ok(())
}
