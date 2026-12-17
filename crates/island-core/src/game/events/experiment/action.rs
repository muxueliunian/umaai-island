//! 行动后的额外输入。训练本身的成败仍由原行动结算。

use std::num::NonZeroU8;

use anyhow::{Context, Result, bail, ensure};
use rand::Rng;
use umaai_core::{Data, Ill};
use umasim::game::{Game, PersonType};

use super::super::{ActionOutcome, AfterAction, EventSource};
use super::{EventChoice, EventEffects, IslandGame, KnownEvent, KnownEvents, Pick};

pub(super) fn extra_probability() -> Result<f64> {
    let p = Data::get()?.event_prob("extra_train")?;
    ensure!((0.0..=1.0).contains(&p), "加练概率越界");
    Ok(p)
}

// 用 0..100 的整数区间保留四个档位，不叠加引擎中的抓娃娃或额外回体。
fn rest(roll: u8) -> (i32, i32) {
    match roll {
        0..=24 => (70, 0),
        25..=86 => (50, 0),
        87..=96 => (30, 0),
        _ => (30, -1),
    }
}

fn outing(roll: u8) -> (i32, i32) {
    match roll {
        0..=39 => (0, 2),
        40..=87 => (10, 1),
        88..=95 => (20, 1),
        _ => (30, 1),
    }
}

impl IslandGame {
    pub(super) fn ordinary_success(&self) -> Option<u8> {
        match self.event_progress.action {
            Some(AfterAction::Training { ordinary }) => ordinary,
            _ => None,
        }
    }

    fn recovery(&self, (vital, mood): (i32, i32)) -> EventEffects {
        let mut effects = EventEffects { vital, ..Default::default() };
        super::apply_mood(&self.base.uma, &mut effects, mood);
        effects
    }

    pub(in crate::game::events) fn experiment_action(
        &mut self,
        day: u8,
        rng: &mut impl Rng,
    ) -> Result<(Option<ActionOutcome>, Vec<KnownEvent>)> {
        let mut events = Vec::new();
        let outcome = match self.event_progress.action {
            Some(AfterAction::Rest) => Some(ActionOutcome::Rest {
                effects: self.recovery(rest(rng.random_range(0..100))),
            }),
            Some(AfterAction::Outing) => Some(ActionOutcome::Outing {
                effects: self.recovery(outing(rng.random_range(0..100))),
            }),
            Some(AfterAction::Injury { severe: true, .. }) => {
                let first = rng.random_range(0..5);
                let other = rng.random_range(0..4);
                Some(ActionOutcome::SevereInjury {
                    extra: [first, other + u8::from(other >= first)],
                })
            }
            Some(AfterAction::Race(entry)) => {
                let result = self.experiment_victory(day, entry, rng)?;
                for story in super::Catalog::get()?.at(day, 3) {
                    let pick = self.trial()?.choices.get(&story.story).copied();
                    events.push(story.event(&self.base.uma, &self.persons, pick)?);
                }
                Some(ActionOutcome::Race { result })
            }
            _ => None,
        };
        self.trial()?.last = Some(KnownEvents::End {
            outcome: outcome.clone(),
            events: events.clone(),
        });
        Ok((outcome, events))
    }

    pub(super) fn extra_training(&self, axis: u8, choice: Pick) -> Result<KnownEvent> {
        let selected = choice.option;
        let mut effects = EventEffects::default();
        match selected.get() {
            1 => {
                let slot = self.person_index_of_type(PersonType::Yayoi).context("理事长缺席")?;
                *effects.stats[..5].get_mut(usize::from(axis)).context("加练格越界")? = 5;
                effects.vital = -5;
                // 台服在有、无爱娇时均预览理事长 +5，不再按编组卡叠加。
                let bond = self.persons.get(slot).context("理事长槽位无效")?.friendship;
                effects.bonds.push((slot, 5.min(100 - bond)));
                // 预览第 2 行是随机治疗一个负面状态（394/16），不能直接假定必解变胖。
                let illness = self.base.uma.flags.ill;
                if !illness.is_empty() {
                    match choice.result.map(NonZeroU8::get) {
                        Some(1) => {}
                        Some(2) => {
                            ensure!(
                                illness.bits().count_ones() == 1 && Ill::ALL_KINDS.contains(illness),
                                "加练治疗对象不唯一或病种未知"
                            );
                            let mut flags = self.base.uma.flags.clone();
                            flags.ill = Ill::NONE;
                            flags.bad_trainer = false;
                            effects.flags = Some(flags);
                        }
                        _ => bail!("有负面状态时加练选一须指定 result，1 不治疗，2 治疗一个"),
                    }
                }
            }
            2 => effects.vital = 5,
            _ => bail!("加练只能选 1 或 2"),
        }
        Ok(KnownEvent {
            story: super::EXTRA,
            source: EventSource::ExtraTraining,
            choice: Some(EventChoice {
                selected,
                total: NonZeroU8::new(2).context("加练选项数")?,
            }),
            max_times: None,
            exclusive_group: None,
            effects,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn recovery_bins_cover_each_integer_percent_once() {
        let bins = |draw: fn(u8) -> (i32, i32)| {
            let mut counts = BTreeMap::new();
            for roll in 0..100 {
                *counts.entry(draw(roll)).or_insert(0) += 1;
            }
            counts
        };
        assert_eq!(
            bins(rest),
            BTreeMap::from([((70, 0), 25), ((50, 0), 62), ((30, 0), 10), ((30, -1), 3)])
        );
        assert_eq!(
            bins(outing),
            BTreeMap::from([((0, 2), 40), ((10, 1), 48), ((20, 1), 8), ((30, 1), 4)])
        );
    }
}
