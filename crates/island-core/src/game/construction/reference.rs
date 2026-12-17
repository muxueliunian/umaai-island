//! 数值对照只使用本地解析出的测试输入与预期，不执行第三方程序，也不接入实际跑局。

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use umasim::game::base::{BaseGame, BasePerson};
use umasim::game::{Game, PersonType};

use crate::game::replay::game_for_replay;
use crate::game::{Action, IslandGame, LearnedSkills, Stage};
use crate::testing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    suite: u8,
    uma: u32,
    deck: [u32; 6],
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    line: usize,
    command: u16,
    level: i32,
    phase: u8,
    speed_skills: u16,
    bonds: [i32; 6],
    facilities: [u16; 6],
    seats: Vec<(usize, Vec<usize>, usize)>,
    lower: [i32; 6],
    upper: [i32; 6],
}

impl Suite {
    fn game(&self, start: &IslandGame) -> Result<IslandGame> {
        // 部分算例无塔克，仅替换五维、卡组和人头以检查离散的训练输入。
        let mut game = start.clone();
        game.base = BaseGame::new(
            self.uma,
            &self.deck,
            start.base.inherit.clone(),
            start.data.initial_limits(),
            &start.base.race_grades,
        )?;
        game.persons.clear();
        game.init_persons()?;
        game.stage = Stage::Train;
        game.base.uma.motivation = 5;
        Ok(game)
    }
}

impl Case {
    fn prepare(&self, game: &mut IslandGame) -> Result<Action> {
        let (day, action) = match self.command {
            3101 => (7, Action::IslandTrain),
            3601..=3605 => (37, Action::Train((self.command - 3601) as u8)),
            id => {
                let i = [101, 105, 102, 103, 106]
                    .iter()
                    .position(|&cmd| cmd == id)
                    .context("普通训练指令无效")?;
                ensure!((1..=5).contains(&self.level), "普通训练等级无效");
                game.base.train_level_count[i] = (self.level - 1) * 4;
                (13, Action::Train(i as u8))
            }
        };
        let previous = if self.phase == 0 {
            None
        } else {
            Some(game.data.assessment(self.phase, 400, 400)?)
        };
        // 只合成训练面板，跳过建设和事件，核对的值只来自前置条件。
        let state = game.progress_mut()?;
        state.current = None;
        state.completed = previous;
        state.tickets = u8::from(self.command == 3101);
        state.facilities = self.facilities;
        state.last_action = day - 1;
        game.base.turn = i32::from(day - 1);
        game.set_learned_skills(LearnedSkills::new(self.speed_skills, 0, 0));
        for (slot, &bond) in self.bonds.iter().enumerate() {
            game.base.deck[slot].friendship = bond;
            game.persons[slot].friendship = bond;
        }
        game.reset_distribution();
        for &(location, ref cards, guests) in &self.seats {
            ensure!(location <= 5 && cards.len() + guests <= 5, "训练格或人数越界");
            ensure!(cards.iter().all(|&i| i < game.base.deck.len()), "卡槽越界");
            let mut indices = cards.clone();
            for _ in 0..guests {
                indices.push(game.persons.len());
                game.add_person(BasePerson {
                    person_type: PersonType::Npc,
                    train_type: -1,
                    ..BasePerson::default()
                });
            }
            if location == 5 {
                game.house = indices;
            } else {
                game.base.distribution[location] = indices.into_iter().map(|i| i as i32).collect();
            }
        }
        Ok(action)
    }
}

#[test]
#[ignore = "需先在本地准备 mee1080/umasim 样例并运行 tests/prepare_umasim.py"]
fn external_umasim_training_layers() -> Result<()> {
    let path = testing::repo_root().join("target/references/umasim-training.json");
    let cases: Vec<Suite> = serde_json::from_slice(&std::fs::read(path)?)?;
    assert_eq!(cases.len(), 12);
    let mut counts = [0; 3];
    let start = game_for_replay()?;
    for suite in cases {
        let sample = suite.game(&start)?;
        for case in suite.cases {
            let key = format!("Test{} 第 {} 行", suite.suite, case.line);
            let mut game = sample.clone();
            let action = case.prepare(&mut game).with_context(|| key.clone())?;
            let actual = game.training_preview(&action).with_context(|| key.clone())?;
            assert_eq!(actual.lower, case.lower, "{key} 下层");
            assert_eq!(actual.upper, case.upper, "{key} 上层");
            counts[match case.command {
                3101 => 0,
                3601..=3605 => 1,
                _ => 2,
            }] += 1;
        }
    }
    assert_eq!(counts, [258, 9, 5]);
    Ok(())
}
