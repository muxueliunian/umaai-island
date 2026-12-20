//! 面板生成前、行动后和评价会的剧本奖励与待处理事件。

mod effects;
mod hints;
mod race;
#[cfg(test)]
mod tests;
mod tucker;

use std::sync::OnceLock;

use anyhow::{Context, Result, bail, ensure};
use rand::Rng;
use umaai_core::Data;
use umaai_core::gamedata::EventData;
use umasim::game::{BaseAction, Game, PersonType};

use super::racing::Entry;
use super::{Action, IslandGame, apply_layer};
use crate::data::Assessment;
pub use hints::HintLedger;
pub(super) use tucker::Tucker;
pub use tucker::TuckerEffect;

/// 每回合只有一次行动，行动结果保留到 End 结算。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TurnOutcome {
    Pending,
    Ready,
    Training { ordinary: Option<u8> },
    Rest,
    CampOuting,
    Outing,
    Injury { train: usize, rate: u8 },
    Race(Entry),
    Settled,
}

/// 非智训练失败后的一种伤情。额外扣减无放回抽取，可与本项重叠。
pub(crate) struct Injury {
    fixed: [i32; 5],
    extra_count: u8,
    /// 行动本身结算后的额外体力回复。
    pub(crate) vitality: i32,
    /// 保护与下限生效前的干劲变化。
    pub(crate) motivation: i32,
    /// 抵挡前触发练习下手的概率。
    pub(crate) bad_trainer: f64,
}

fn severe_probability(rate: u8) -> Result<f64> {
    ensure!(rate <= 100, "训练失败率越界 {rate}");
    Ok(f64::from(rate) / 100.0)
}

fn bad_trainer_probability(event: &EventData) -> Result<f64> {
    // 只读首选项中练习下手的百分数。轻伤两行合计 99，不能按权重归一化。
    let rows = event.choices.first().context("训练失败事件缺少首选项")?;
    let mut hits = rows
        .iter()
        .filter(|row| row.add_flags.as_ref().is_some_and(|f| f.bad_trainer));
    let rate = hits.next().context("训练失败事件缺少练习下手概率")?.prob;
    ensure!(hits.next().is_none(), "训练失败事件重复配置练习下手");
    ensure!((0..=100).contains(&rate), "练习下手概率越界 {rate}");
    Ok(f64::from(rate) / 100.0)
}

// 引擎的 Data 在进程内只初始化一次。仅缓存读取成功的概率，允许初始化前的查询报错后重试。
fn bad_trainer_rates() -> Result<[f64; 2]> {
    static RATES: OnceLock<[f64; 2]> = OnceLock::new();
    if let Some(&rates) = RATES.get() {
        return Ok(rates);
    }
    let data = Data::get()?;
    let rates = [
        bad_trainer_probability(data.system_event("training_fail")?)?,
        bad_trainer_probability(data.system_event("training_fail_low")?)?,
    ];
    Ok(*RATES.get_or_init(|| rates))
}

impl Injury {
    const EXTRA_DELTA: i32 = -10;

    fn new(train: usize, severe: bool) -> Result<Self> {
        ensure!(train < 4, "伤情训练格越界");
        let mut fixed = [0; 5];
        fixed[train] = if severe { -10 } else { -5 };
        let [light_rate, severe_rate] = bad_trainer_rates()?;
        Ok(Self {
            fixed,
            extra_count: if severe { 2 } else { 0 },
            vitality: if severe { 10 } else { 0 },
            motivation: if severe { -3 } else { -1 },
            bad_trainer: if severe { severe_rate } else { light_rate },
        })
    }

    fn sample_stats(&self, rng: &mut impl Rng) -> [i32; 5] {
        let mut changes = self.fixed;
        if self.extra_count > 0 {
            for i in rand::seq::index::sample(rng, changes.len(), usize::from(self.extra_count)).iter() {
                changes[i] += Self::EXTRA_DELTA;
            }
        }
        changes
    }

    /// 按每项入选概率求五维边际和，传给回调的增量已合并本项与额外扣减。
    pub(crate) fn expected_stats(&self, mut score: impl FnMut(usize, i32) -> Result<f64>) -> Result<f64> {
        let p = f64::from(self.extra_count) / 5.0;
        let mut sum = 0.0;
        for (i, fixed) in self.fixed.into_iter().enumerate() {
            sum += (1.0 - p) * score(i, fixed)?;
            if self.extra_count > 0 {
                sum += p * score(i, fixed + Self::EXTRA_DELTA)?;
            }
        }
        Ok(sum)
    }
}

impl IslandGame {
    /// 非智训练已经失败时，返回轻伤和重伤各自的条件概率与结算效果，不抽样。
    pub(crate) fn injury_branches(train: usize, rate: u8) -> Result<[(f64, Injury); 2]> {
        let p = severe_probability(rate)?;
        Ok([(1.0 - p, Injury::new(train, false)?), (p, Injury::new(train, true)?)])
    }

    pub(super) fn before_panel(&mut self, day: u8, rng: &mut impl Rng) -> Result<()> {
        self.begin_tucker(day, rng)?;
        if self.progress_mut()?.begin(day)? {
            self.award_support_hint(rng)?;
        }
        Ok(())
    }

    fn settle_construction(&mut self, day: u8, rng: &mut impl Rng) -> Result<()> {
        if self.progress_mut()?.end(day)? {
            self.award_support_hint(rng)?;
        }
        Ok(())
    }

    // 待选队列只含已经下发的事件。角色新年之后，已解锁且尚未领取的塔克新年仍须结算。
    pub(super) fn finish_online_event(&mut self, rng: &mut impl Rng) -> Result<()> {
        if self.outcome == TurnOutcome::Settled {
            let day = self.day()?;
            self.settle_construction(day, rng)?;
            self.check_race_deadline(day)?;
        } else if let Some(event) = self.tucker_new_year() {
            self.resolve_event(&event, 0, rng)?;
        }
        Ok(())
    }

    pub(super) fn end_events(&mut self, day: u8, rng: &mut impl Rng) -> Result<()> {
        self.after_action(rng)?;
        self.settle_construction(day, rng)?;
        for slot in std::mem::take(&mut self.pending_hints) {
            self.award_training_hint(slot, rng)?;
        }
        self.finish_tucker_training(rng)?;
        match day {
            49 => self
                .base
                .unresolved_events
                .push(Data::get()?.system_event("ticket")?.clone()),
            65 if self.base.friend.card_id.is_some() => self.add_skill_hint(20046, 2, 1)?,
            78 => {
                ensure!(self.race_entered(), "T78 缺少决赛");
                self.scenario_ending()?;
                self.finish_tucker()?;
                self.base
                    .unresolved_events
                    .push(Data::get()?.system_event("ending")?.clone());
            }
            _ => {}
        }
        self.check_race_deadline(day)
    }

    pub(super) fn review_events(&mut self, rng: &mut impl Rng) -> Result<Assessment> {
        let assessment = self.progress_mut()?.review()?;
        let (period, result) = (assessment.period, assessment.result);
        let great = result == 2;
        let uma = &mut self.base.uma;
        uma.vital = (uma.vital + i32::from(assessment.recovery)).min(uma.max_vital);
        self.review_bonus(period, great)?;
        self.award_support_hint(rng)?;
        if great {
            self.great_reviews += 1;
            if matches!(period, 2 | 4) {
                self.review_levels += 1;
            }
        }
        Ok(assessment)
    }

    // 只含固定部分。支援卡灵感和理事长牵绊各走自己的入口。
    fn review_bonus(&mut self, period: u8, great: bool) -> Result<()> {
        let rewards = if great {
            [(10, 60), (15, 120), (20, 150), (25, 200), (35, 300)]
        } else {
            [(5, 30), (10, 60), (15, 75), (20, 100), (25, 150)]
        };
        let index = period.checked_sub(1).context("评价从第一期开始")?;
        let &(s, pt) = rewards.get(usize::from(index)).context("评价期次越界")?;
        self.award_stats([s, s, s, s, s, pt])?;
        if period == 5 {
            let (rarity, level) = if great { (2, 1) } else { (1, 2) };
            self.add_skill_hint(20051, rarity, level)?;
        }
        Ok(())
    }

    fn scenario_ending(&mut self) -> Result<()> {
        ensure!(
            self.progress()?.last_result().is_some_and(|v| v.0 == 5),
            "缺少第五次评价"
        );
        if self.great_reviews == 5 {
            self.award_stats([55, 55, 55, 55, 55, 540])?;
            self.add_skill_hint(21036, 2, 1)
        } else {
            self.award_stats([45, 45, 45, 45, 45, 420])?;
            self.add_skill_hint(21036, 1, 3)
        }
    }

    pub(super) fn race_entered(&self) -> bool {
        matches!(self.outcome, TurnOutcome::Race(_))
    }

    pub(super) fn enter_race(&mut self, action: &Action) -> Result<()> {
        let day = self.day()?;
        let entry = self.prepare_entry(day, action)?;
        self.record_action(day, 0, false)?;
        self.outcome = TurnOutcome::Race(entry);
        Ok(())
    }

    pub(super) fn queue_recovery(&mut self, action: &Action) -> Result<()> {
        let pending = match action {
            Action::Rest => TurnOutcome::Rest,
            Action::CampOuting => TurnOutcome::CampOuting,
            Action::Outing => TurnOutcome::Outing,
            _ => bail!("不是休息或外出指令"),
        };
        self.record_action(self.day()?, 0, false)?;
        self.outcome = pending;
        Ok(())
    }

    pub(super) fn note_training(&mut self, action: &Action) -> Result<()> {
        let ordinary = match *action {
            Action::Train(axis @ 0..=4) if !super::schedule::camp(self.day()?) => Some(axis),
            Action::Train(0..=4) | Action::IslandTrain => None,
            _ => bail!("成功训练来源无效"),
        };
        self.outcome = TurnOutcome::Training { ordinary };
        Ok(())
    }

    /// 失败率以行动前面板为准。智力失败的体力收益已在行动本身处理。
    pub(super) fn queue_training_failure(&mut self, action: &Action, rate: u8) -> Result<()> {
        let Action::Train(slot @ 0..=4) = action else {
            bail!("失败训练格无效");
        };
        if *slot != 4 {
            self.outcome = TurnOutcome::Injury {
                train: usize::from(*slot),
                rate,
            };
        }
        Ok(())
    }

    fn after_action(&mut self, rng: &mut impl Rng) -> Result<()> {
        match self.outcome {
            TurnOutcome::Rest => BaseAction::do_sleep(&mut self.base, rng)?,
            TurnOutcome::Outing => BaseAction::do_normal_outing(&mut self.base, rng)?,
            TurnOutcome::CampOuting => {
                let uma = &mut self.base.uma;
                uma.vital = (uma.vital + 40).min(uma.max_vital);
                uma.add_motivation(1);
            }
            TurnOutcome::Race(entry) => self.finish_race(entry)?,
            TurnOutcome::Injury { train, rate } => {
                let severe = rng.random_bool(severe_probability(rate)?);
                let injury = Injury::new(train, severe)?;
                let changes = injury.sample_stats(rng);
                if rng.random_bool(injury.bad_trainer) {
                    self.set_event_flags(self.bad_trainer_flags());
                }
                let uma = &mut self.base.uma;
                for (i, delta) in changes.into_iter().enumerate() {
                    uma.five_status[i] = apply_layer(uma.five_status[i], uma.five_status_limit[i], delta)?;
                }
                uma.vital = (uma.vital + injury.vitality).min(uma.max_vital);
                uma.add_motivation(injury.motivation);
            }
            TurnOutcome::Training { ordinary: Some(axis) } => {
                let data = Data::get()?;
                if rng.random_bool(data.event_prob("extra_train")?) {
                    let mut event = data.system_event("extra_train")?.clone();
                    event.person_index = self.person_index_of_type(PersonType::Yayoi).map(|slot| slot as i32);
                    let choice = event
                        .choices
                        .first_mut()
                        .and_then(|group| group.first_mut())
                        .context("缺少加练选项")?;
                    choice.value.status_pt[usize::from(axis)] = 5;
                    self.base.unresolved_events.push(event);
                }
            }
            TurnOutcome::Ready | TurnOutcome::Training { ordinary: None } => {}
            _ => bail!("行动结果未就绪或已结算"),
        }
        Ok(())
    }
}
