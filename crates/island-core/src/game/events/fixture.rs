//! 只给专测其他机制的合成局提供明确的事件输入。真实事件的实结由独立回放测试覆盖。

use rand::rngs::StdRng;
use umasim::game::{Game, Trainer};

use super::*;
use crate::game::Stage;

fn fixture_fixed(day: u8) -> Option<FixedEvent> {
    let pt = |n| EventEffects {
        stats: [0, 0, 0, 0, 0, n],
        ..Default::default()
    };
    match day {
        1 => Some(FixedEvent::Debut),
        25 | 49 => Some(FixedEvent::NewYear {
            choice: 3,
            effects: pt(if day == 25 { 20 } else { 35 }),
        }),
        // 合成局的继承只给一技能点，避免改变训练和建设测试的起点。
        31 | 55 => Some(FixedEvent::Inheritance {
            effects: pt(1),
            aptitudes: None,
        }),
        _ => None,
    }
}

impl IslandGame {
    // 旧建设和分支测试使用固定输入，不能作为游戏奖励公式。
    fn fixture_race(&self, entry: Entry) -> Result<ActionOutcome> {
        use crate::game::RaceGoal::{Met, NotRequired};
        let day = self.day()?;
        let (program_id, goal) = match (self.base.uma.uma_id, day) {
            (_, 74) => (2008, Met),
            (_, 76) => (2114, Met),
            (_, 78) => (2211, Met),
            (102902, 29) => (169, NotRequired),
            (102902, 49) => (6, NotRequired),
            (102902, _) => {
                let id = [
                    (12, 1090),
                    (23, 623),
                    (31, 162),
                    (34, 165),
                    (38, 103),
                    (44, 167),
                    (54, 3),
                    (57, 5),
                    (69, 77),
                    (70, 79),
                ];
                (id.into_iter().find(|&(d, _)| d == day).context("缺少实录赛程")?.1, Met)
            }
            (100101, _) => {
                let id = [(12, 1069), (27, 181), (34, 166), (44, 168), (56, 4), (70, 79), (72, 81)];
                (id.into_iter().find(|&(d, _)| d == day).context("缺少测试赛程")?.1, Met)
            }
            _ => bail!("该合成局没有 T{day} 的赛果"),
        };
        let (stats, development) = match day {
            12 => ([0, 0, 3, 3, 3, 39], 60),
            23 => ([3, 3, 3, 3, 3, 58], 61),
            29 => ([0, 10, 0, 0, 0, 45], 62),
            38 => ([3, 0, 3, 3, 3, 45], 62),
            49 => ([0, 10, 0, 0, 0, 45], 63),
            74 => ([13, 13, 13, 13, 13, 52], 0),
            76 => ([13, 13, 13, 13, 13, 78], 0),
            78 => ([13, 13, 13, 13, 13, 104], 0),
            27 | 31 | 34 | 44 => ([3, 3, 3, 3, 3, 58], 62),
            54 | 56 | 57 => ([3, 3, 3, 3, 3, 58], 63),
            _ => ([3, 3, 3, 3, 3, 58], 0),
        };
        let mut effects = EventEffects { stats, ..Default::default() };
        if goal == NotRequired {
            effects.vital = -15;
        } else if day <= 72 {
            let chair = self
                .person_index_of_type(umasim::game::PersonType::Yayoi)
                .context("理事长")?;
            let amount = (100 - self.persons[chair].friendship).min(4);
            if amount > 0 {
                effects.bonds.push((chair, amount));
            }
        }
        Ok(ActionOutcome::Race {
            result: RaceResult {
                program_id,
                rank: 1,
                fans: entry.fans.unwrap_or_default() + 100_000,
                effects,
                development,
                goal,
            },
        })
    }

    pub(super) fn fixture_outcome(&self) -> Result<Option<ActionOutcome>> {
        Ok(match self.event_progress.action {
            Some(AfterAction::Race(entry)) => Some(self.fixture_race(entry)?),
            Some(AfterAction::Rest) => Some(ActionOutcome::Rest {
                effects: EventEffects {
                    vital: 50,
                    ..Default::default()
                },
            }),
            Some(AfterAction::Outing) => Some(ActionOutcome::Outing {
                effects: EventEffects {
                    vital: 10,
                    ..Default::default()
                },
            }),
            Some(AfterAction::Injury { severe: true, .. }) => Some(ActionOutcome::SevereInjury { extra: [0, 1] }),
            _ => None,
        })
    }

    pub(in crate::game) fn run_fixture_events(&mut self, day: u8) -> Result<()> {
        let events = Vec::new();
        let input = match self.stage {
            Stage::Begin if !self.board_ready => KnownEvents::Begin {
                fixed: fixture_fixed(day),
                events,
            },
            Stage::End if !self.event_progress.end_complete(day) => KnownEvents::End {
                outcome: self.fixture_outcome()?,
                events,
            },
            _ => return self.run_event_stage(day),
        };
        self.settle_events(day, input)
    }

    pub(in crate::game) fn run_fixture_stage<T: Trainer<Self>>(
        &mut self,
        trainer: &T,
        decision: &mut StdRng,
    ) -> Result<()> {
        match self.stage {
            Stage::Begin | Stage::End => self.run_fixture_events(self.day()?),
            _ => self.run_stage(trainer, decision),
        }
    }
}
