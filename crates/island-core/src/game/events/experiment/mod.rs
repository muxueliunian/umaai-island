//! 独立的实验输入源。仅在开局显式选择，结算、回滚和规则流与已知事件共用。

mod action;
mod catalog;
mod draw;
mod victory;

pub use victory::RaceComparison;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::num::NonZeroU8;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use rand::Rng;
use serde::Deserialize;
use umaai::Config;
use umasim::game::Uma;

use super::{EventChoice, EventEffects, FixedEvent, IslandGame, KnownEvent, KnownEvents};
use crate::IslandData;
use crate::game::Aptitudes;
use catalog::{Catalog, Kind, Story};

const EXTRA: u32 = 501029715;

/// 台服雪之美人六卡的局前实验情景。选择和候选结果均从 1 起算。
///
/// 用 serde 从 JSON 读取。固定两次继承，不接受逐回合实录或未来面板。
/// 多结果选项必须明确给出 result。缺失效果不会改抽别的剧情。
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Experiment {
    seed: u64,
    opening_fans: u32,
    races: Option<victory::Assumptions>,
    inheritance: [Inheritance; 2],
    choices: BTreeMap<u32, Pick>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inheritance {
    effects: EventEffects,
    aptitudes: Option<Aptitudes>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pick {
    option: NonZeroU8,
    result: Option<NonZeroU8>,
}

/// 不存储后续回合的实录。副本共享参数，只有最近一次成功结算的输入随局面变化。
#[derive(Clone, Debug, PartialEq)]
pub(in crate::game) struct Trial {
    races: Option<Arc<victory::Season>>,
    choices: Arc<BTreeMap<u32, Pick>>,
    inheritance: Arc<[Inheritance; 2]>,
    last: Option<KnownEvents>,
}

impl Inheritance {
    fn validate(&self, day: u8) -> Result<()> {
        if let Some(aptitudes) = &self.aptitudes {
            aptitudes.validate()?;
        }
        let effect = &self.effects;
        effect.validate_hints().with_context(|| format!("T{day} 继承灵感"))?;
        ensure!(
            effect.vital == 0
                && effect.max_vital == 0
                && effect.motivation == 0
                && effect.flags.is_none()
                && effect.bonds.is_empty()
                && effect.stats.iter().chain(&effect.limits).all(|&v| v >= 0)
                && (effect.stats != [0; 6]
                    || effect.limits != [0; 5]
                    || !effect.hints.is_empty()
                    || self.aptitudes.is_some()),
            "T{day} 继承情景为空或含非法增量"
        );
        Ok(())
    }
}

impl Experiment {
    /// 建立实验局，使用归档指定的台服角色和卡组。通用配置只提供开局因子及比赛等级表。
    pub fn start(self, config: &Config, data: Arc<IslandData>) -> Result<IslandGame> {
        let catalog = Catalog::get()?;
        self.validate(catalog)?;
        let mut game = IslandGame::newgame(
            catalog.uma,
            &catalog.deck,
            config.inherit(),
            config.race_grades()?,
            data,
        )?;
        game.use_taiwan_training()?;
        let trial = Trial {
            races: self
                .races
                .map(|input| game.prepare_season(input))
                .transpose()?
                .map(Arc::new),
            choices: Arc::new(self.choices),
            inheritance: Arc::new(self.inheritance),
            last: None,
        };
        game.open_trial(self.seed, self.opening_fans, trial);
        Ok(game)
    }

    fn validate(&self, catalog: &Catalog) -> Result<()> {
        for (event, day) in self.inheritance.iter().zip([31, 55]) {
            event.validate(day)?;
        }
        for (&id, pick) in &self.choices {
            if id == EXTRA {
                ensure!(
                    matches!(
                        (pick.option.get(), pick.result.map(NonZeroU8::get)),
                        (1, None | Some(1 | 2)) | (2, None)
                    ),
                    "加练选择或结果越界"
                );
                continue;
            }
            let story = catalog.find(id)?;
            ensure!(story.modeled(), "剧情 {id} 的触发条件未建模");
            story.choose(Some(*pick))?;
        }
        Ok(())
    }
}

fn apply_mood(uma: &Uma, effects: &mut EventEffects, delta: i32) {
    let mut after = uma.clone();
    after.add_motivation(delta);
    effects.motivation = after.motivation - uma.motivation;
    if after.flags != uma.flags {
        effects.flags = Some(after.flags);
    }
}

impl Trial {
    fn fixed(&self, uma: &Uma, day: u8) -> Result<Option<FixedEvent>> {
        Ok(Some(match day {
            1 => FixedEvent::Debut,
            25 | 49 => {
                let story = Catalog::get()?.new_year(day)?;
                let (choice, outcome) = story.choose(self.choices.get(&story.story).copied())?;
                let choice = choice.context("缺少新年选项")?.selected.get();
                FixedEvent::NewYear {
                    choice,
                    effects: outcome.effects(uma, &[], None)?,
                }
            }
            31 | 55 => {
                let i = usize::from(day == 55);
                let inherit = &self.inheritance[i];
                FixedEvent::Inheritance {
                    effects: inherit.effects.clone(),
                    aptitudes: inherit.aptitudes,
                }
            }
            _ => return Ok(None),
        }))
    }
}

impl IslandGame {
    fn open_trial(&mut self, seed: u64, fans: u32, trial: Trial) {
        self.fans = Some(fans);
        self.init_streams(seed);
        self.experiment = Some(trial);
    }

    /// 上一个已提交的实验 Begin 或 End 输入。未进入实验或尚未结算时为 None。
    pub fn experiment_input(&self) -> Option<&KnownEvents> {
        self.experiment.as_ref()?.last.as_ref()
    }

    fn trial(&mut self) -> Result<&mut Trial> {
        self.experiment.as_mut().context("当前未启用实验情景")
    }

    pub(super) fn experiment_fixed(&mut self, day: u8) -> Result<Option<FixedEvent>> {
        let trial = self.experiment.as_ref().context("当前未启用实验情景")?;
        let fixed = trial.fixed(&self.base.uma, day)?;
        self.trial()?.last = Some(KnownEvents::Begin {
            fixed: fixed.clone(),
            events: Vec::new(),
        });
        Ok(fixed)
    }

    // 逐笔在发放时把基础奖励转换为净值，避免使用塔克事件前的干劲或牵绊。
    fn submit_generated(&mut self, day: u8, event: KnownEvent) -> Result<()> {
        self.apply_known_events(day, std::slice::from_ref(&event))?;
        let batch = self.trial()?.last.as_mut().context("缺少当前阶段实验输入")?;
        let (KnownEvents::Begin { events, .. } | KnownEvents::End { events, .. }) = batch;
        events.push(event);
        batch.check_groups()
    }

    fn grant_story(&mut self, day: u8, story: &Story) -> Result<()> {
        let pick = self.trial()?.choices.get(&story.story).copied();
        let event = story
            .event(&self.base.uma, &self.persons, pick)
            .with_context(|| format!("T{day} 剧情 {}", story.story))?;
        self.submit_generated(day, event)
    }

    pub(super) fn experiment_stories(&mut self, day: u8, rng: &mut impl Rng) -> Result<()> {
        let catalog = Catalog::get()?;
        for story in catalog.at(day, 1) {
            self.grant_story(day, story)?;
        }
        if let Some(story) = catalog.draw(day, &self.event_progress, rng)? {
            self.grant_story(day, story)?;
        }
        Ok(())
    }

    pub(super) fn experiment_followups(&mut self, day: u8, rng: &mut impl Rng) -> Result<()> {
        if let Some(axis) = self.ordinary_success()
            && rng.random_bool(action::extra_probability()?)
        {
            let choice = *self.trial()?.choices.get(&EXTRA).context("加练缺少选项")?;
            let event = self.extra_training(axis, choice)?;
            self.submit_generated(day, event)?;
        }
        for story in Catalog::get()?.at(day, 6) {
            self.grant_story(day, story)?;
        }
        Ok(())
    }
}
