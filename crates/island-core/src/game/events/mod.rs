//! 合并行动后的各笔独立奖励。行动结果与事件结果分属策略流和事件流。

mod effects;
mod experiment;
#[cfg(test)]
mod fixture;
mod hints;
mod known;
mod race;
#[cfg(test)]
mod tests;
mod tucker;

use std::collections::BTreeMap;
use std::num::{NonZeroU8, NonZeroU32};

use anyhow::{Context, Result, bail, ensure};
use rand::Rng;

use super::racing::Entry;
use super::{Action, IslandGame};
pub use effects::EventEffects;
pub(super) use experiment::Trial;
pub use experiment::{Experiment, RaceComparison};
pub use hints::HintLedger;
pub(super) use hints::{HintDraw, HintInput};
pub use known::{ActionOutcome, EventChoice, EventSource, FixedEvent, KnownEvent, KnownEvents, RaceResult};
pub(super) use tucker::Tucker;
pub use tucker::{TuckerCheck, TuckerRepeat, TuckerReport};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AfterAction {
    Training { ordinary: Option<u8> },
    Rest,
    CampOuting,
    Outing,
    Injury { train: usize, severe: bool },
    Race(Entry),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct EventProgress {
    // 同一回合只有一种行动结果。保留至换日，结算完成单独由 last_end 判断。
    action: Option<AfterAction>,
    last_end: u8,
    great_reviews: u8,
    // 一项剧情的次数和上限绑定来源。不能靠换选项或省略上限绕过。
    counts: BTreeMap<(u32, Option<usize>), (u8, Option<NonZeroU8>)>,
    chains: BTreeMap<(usize, NonZeroU32), u8>,
    unique: Option<(NonZeroU32, NonZeroU8)>,
}

impl EventProgress {
    pub(super) fn end_complete(&self, day: u8) -> bool {
        self.last_end == day
    }

    fn queue(&mut self, action: AfterAction) -> Result<()> {
        ensure!(self.action.is_none(), "本回合已经登记了行动结果");
        self.action = Some(action);
        Ok(())
    }

    pub(super) fn complete_end(&mut self, day: u8) -> Result<()> {
        ensure!(day > self.last_end, "T{day} 之前已经完成了本回合或更晚的结算");
        self.last_end = day;
        Ok(())
    }

    fn eligible_story(&self, id: u32, slot: Option<usize>, chain: Option<(NonZeroU32, NonZeroU8)>) -> bool {
        if self.counts.contains_key(&(id, slot)) {
            return false;
        }
        match chain {
            Some((series, step)) => slot.is_some_and(|index| {
                let previous = self.chains.get(&(index, series)).copied().unwrap_or(0);
                previous == step.get() - 1
            }),
            None => true,
        }
    }

    fn record_review(&mut self, period: u8, result: u8) -> bool {
        if result != 2 {
            return false;
        }
        self.great_reviews += 1;
        matches!(period, 2 | 4)
    }

    pub(super) fn next_day(&mut self) {
        self.action = None;
    }

    pub(super) fn great_reviews(&self) -> u8 {
        self.great_reviews
    }
}

impl IslandGame {
    pub(super) fn race_entered(&self) -> bool {
        matches!(self.event_progress.action, Some(AfterAction::Race(_)))
    }

    pub(super) fn note_training(&mut self, action: &Action) -> Result<()> {
        // last_train 会保留上一次普通训练，不能用来推断本回合能否加练。
        let ordinary = match *action {
            Action::Train(axis @ 0..=4) if !super::schedule::camp(self.day()?) => Some(axis),
            Action::Train(0..=4) | Action::IslandTrain => None,
            _ => bail!("成功训练来源无效"),
        };
        self.event_progress.queue(AfterAction::Training { ordinary })
    }

    pub(super) fn begin_stories(
        &mut self,
        day: u8,
        batch: Option<KnownEvents>,
        rng: &mut impl Rng,
        hints: &mut HintInput<'_>,
    ) -> Result<()> {
        let (fixed, recorded) = match batch {
            Some(KnownEvents::Begin { fixed, events }) => (fixed, Some(events)),
            None if self.experiment.is_some() => (self.experiment_fixed(day)?, None),
            _ => bail!("T{day} 缺少 Begin 事件实录，需用 settle_events 显式提供结果"),
        };
        if self.progress_mut()?.begin(day)? {
            self.award_support_hint(rng, hints)?;
        }
        self.apply_fixed(day, fixed)?;
        if matches!(day, 31 | 55) {
            self.update_race_filter()?;
        }
        self.begin_tucker(day, rng)?;
        if let Some(events) = recorded {
            self.apply_known_events(day, &events)?;
        } else {
            self.experiment_stories(day, rng)?;
        }
        Ok(())
    }

    pub(super) fn end_events(
        &mut self,
        day: u8,
        batch: Option<KnownEvents>,
        rng: &mut impl Rng,
        hints: &mut HintInput<'_>,
    ) -> Result<()> {
        let (outcome, events) = match batch {
            Some(KnownEvents::End { outcome, events }) => (outcome, events),
            None if self.experiment.is_some() => self.experiment_action(day, rng)?,
            _ => bail!("T{day} 缺少 End 事件实录，需用 settle_events 显式提供结果"),
        };
        // 赛前角色剧情可以改变赛奖的起始属性，不能推迟到比赛入账后。
        let mut pre = 0;
        for (index, event) in events.iter().enumerate() {
            if event.before_race()? {
                ensure!(index == pre && self.race_entered(), "赛前剧情必须置于比赛奖励前");
                pre += 1;
            }
        }
        self.apply_known_events(day, &events[..pre])?;
        let events = &events[pre..];
        if let Some(event) = self.event_progress.action {
            self.after_action(event, outcome)?;
        } else {
            ensure!(outcome.is_none(), "当前行动无待结算的结果");
        }
        // 赛后记者在建设或剧本结局之前。角色结局只在剧本和塔克之后。
        let mut early = 0;
        for (index, event) in events.iter().enumerate() {
            if event.after_race()? {
                ensure!(index == early && self.race_entered(), "赛后剧情顺序有误或缺少比赛");
                early += 1;
            }
        }
        let late = events
            .iter()
            .rev()
            .take_while(|e| e.source == EventSource::Ending)
            .count();
        ensure!(late <= 1, "角色结局重复");
        ensure!(late == 0 || (day == 78 && self.race_entered()), "尚未到育成马结局");
        let middle = &events[early..events.len() - late];
        ensure!(
            middle
                .iter()
                .all(|e| !matches!(e.source, EventSource::Reporter | EventSource::Ending)),
            "赛后记者或育成马结局顺序有误"
        );
        if self.career_failure().is_some() {
            ensure!(
                late == 0 && !events.iter().any(|e| e.source == EventSource::Reporter),
                "失败不能发放结局奖励"
            );
        }
        self.apply_known_events(day, &events[..early])?;
        if self.race_entered() {
            self.credit_finish(day)?;
        }
        if self.career_failure().is_some() {
            self.apply_known_events(day, middle)?;
            return Ok(());
        }
        if self.progress_mut()?.end(day)? {
            // 即使本次节点不足以支付下一项建设，仍有建设事件。
            self.award_support_hint(rng, hints)?;
        }
        for slot in std::mem::take(&mut self.pending_hints) {
            self.award_training_hint(slot, rng, hints)?;
        }
        self.finish_tucker_training(rng)?;
        self.apply_known_events(day, middle)?;
        if self.experiment.is_some() {
            self.experiment_followups(day, rng)?;
        }
        self.check_race_deadline(day)?;
        if self.career_failure().is_some() {
            return Ok(());
        }
        match day {
            // 编入塔克的离线局选她的链接技能，赠券在本回合 Begin 已处理。
            65 => self.add_skill_hint(20046, 2, 1)?,
            78 if self.race_entered() => {
                self.scenario_ending()?;
                self.finish_tucker()?;
                self.apply_known_events(day, &events[events.len() - late..])?;
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn review_events(&mut self, rng: &mut impl Rng, hints: &mut HintInput<'_>) -> Result<(u8, u8)> {
        let assessment = self.progress_mut()?.review()?;
        let (period, result) = (assessment.period, assessment.result);
        let great = result == 2;
        let uma = &mut self.base.uma;
        uma.vital = (uma.vital + i32::from(assessment.recovery)).min(uma.max_vital);
        self.review_bonus(period, great)?;
        self.award_support_hint(rng, hints)?;
        if self.event_progress.record_review(period, result) {
            self.review_levels += 1;
        }
        Ok((period, result))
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
        if self.event_progress.great_reviews == 5 {
            self.award_stats([55, 55, 55, 55, 55, 540])?;
            self.add_skill_hint(21036, 2, 1)
        } else {
            self.award_stats([45, 45, 45, 45, 45, 420])?;
            self.add_skill_hint(21036, 1, 3)
        }
    }

    pub(super) fn queue_recovery(&mut self, action: &Action) -> Result<()> {
        let pending = match action {
            Action::Rest => AfterAction::Rest,
            Action::CampOuting => AfterAction::CampOuting,
            Action::Outing => AfterAction::Outing,
            _ => bail!("不是休息或外出指令"),
        };
        self.record_action(self.day()?, 0, false)?;
        self.event_progress.queue(pending)
    }

    pub(super) fn enter_race(&mut self, action: &Action) -> Result<()> {
        let day = self.day()?;
        let entry = self.prepare_entry(day, action)?;
        if self.experiment.is_some() {
            self.check_experiment_entry(day, entry)?;
        }
        // 此时只登记参赛。收到实际名次后才更新获胜记录。
        self.record_action(day, 0, false)?;
        // 赛前粉丝数不能充当赛后的实际人数。
        self.fans = None;
        self.event_progress.queue(AfterAction::Race(entry))
    }

    /// 失败率以行动前面板为准。智力失败的体力收益已在行动本身处理。
    pub(super) fn queue_training_failure(&mut self, action: &Action, rate: u8) -> Result<()> {
        let Action::Train(slot @ 0..=4) = action else {
            bail!("失败训练格无效");
        };
        if *slot != 4 {
            self.event_progress.queue(AfterAction::Injury {
                train: usize::from(*slot),
                severe: rate >= 30,
            })?;
        }
        Ok(())
    }

    fn after_action(&mut self, event: AfterAction, outcome: Option<ActionOutcome>) -> Result<()> {
        match (event, outcome) {
            (AfterAction::Training { .. }, None) => Ok(()),
            (AfterAction::Training { .. }, Some(_)) => bail!("成功训练没有待补录的行动结果"),
            (AfterAction::Rest, Some(ActionOutcome::Rest { effects }))
            | (AfterAction::Outing, Some(ActionOutcome::Outing { effects })) => self.apply_effects(&effects),
            (AfterAction::CampOuting, None) => {
                let uma = &mut self.base.uma;
                uma.vital = (uma.vital + 40).min(uma.max_vital);
                uma.add_motivation(1);
                Ok(())
            }
            (AfterAction::Race(entry), Some(ActionOutcome::Race { result })) => self.finish_race(entry, result),
            (AfterAction::Race(_), _) => bail!("参赛后缺少真实赛果、奖励或粉丝数"),
            (AfterAction::Injury { train, severe }, result) => {
                let uma = &mut self.base.uma;
                let mut losses = [0; 5];
                losses[train] = if severe { 10 } else { 5 };
                match (severe, result) {
                    (true, Some(ActionOutcome::SevereInjury { extra: [a, b] })) => {
                        ensure!(a < 5 && b < 5 && a != b, "重伤须提供不同的两项额外损失");
                        losses[usize::from(a)] += 10;
                        losses[usize::from(b)] += 10;
                        uma.vital = (uma.vital + 10).min(uma.max_vital);
                    }
                    (false, None) => {}
                    (true, _) => bail!("重伤缺少额外损失的两项属性"),
                    (false, _) => bail!("轻伤不能附加其他结算结果"),
                }
                for (value, loss) in uma.five_status.iter_mut().zip(losses) {
                    *value = (*value - loss).max(0);
                }
                uma.add_motivation(if severe { -2 } else { -1 });
                Ok(())
            }
            (AfterAction::Rest, _) => bail!("缺少本次休息的实际结果"),
            (AfterAction::Outing, _) => bail!("缺少普通外出的实际结果"),
            _ => bail!("已提供的行动结果与本次行动不符"),
        }
    }
}
