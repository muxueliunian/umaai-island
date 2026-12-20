//! 建设计划、发展 Pt、岛训券和评价会共用的推进状态。

mod plan;
#[cfg(test)]
mod reference;
mod restore;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use umasim::game::{PersonType, SupportCard};

use super::IslandGame;
use crate::IslandData;
use crate::config::PlanningWeights;
use crate::data::{Assessment, Bonuses, Facilities, PlanWindow};
pub use plan::BuildPlan;
use plan::CommittedPlan;
pub(crate) use plan::PlanPreview;
pub use restore::{CheckPoint, ConstructionInput, LegalUpgrade, PlanEntry, PlanningInput};

/// 当前规划窗口的合法等价代表。推演时直接持有一份贪心计划。
pub(super) enum PlanChoices {
    Greedy(BuildPlan),
    All(Vec<BuildPlan>),
}

/// 本期进度与实际库存，不包含待建设的目标清单。
#[derive(Clone, Copy, Default)]
pub(super) struct Resources {
    /// 本期累计发展 Pt。
    pub(super) points: u32,
    /// 已实际结算的最高建设节点。
    pub(super) settled: u16,
    /// 当前岛训券库存。
    pub(super) tickets: u8,
}

/// 建设与评价的只读快照。回合按游戏内 T1–T78 计。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ConstructionView {
    /// 当前计划使用的预算档位。
    pub deck_id: u8,
    /// 可用预算。提交评价后切到下一期，末期评价后为零。
    pub budget: u16,
    /// 发展 Pt。评价提交至结果事件之间仍为上一期实结值。
    pub points: u32,
    /// 实有岛训券，包括暂时不能使用的券。
    pub tickets: u8,
    /// 已建成状态，按速、耐、力、根、智、海之家排列。
    pub facilities: [u16; 6],
    /// 当前锁定的完整目标状态，按建设优先级排列。
    pub plan: Vec<u16>,
    /// 本期已经结算的最高进度线，未结算为零。
    pub settled: u16,
    /// 最近一次已生效的评价期次及结果档位。
    pub last_result: Option<(u8, u8)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Period {
    number: u8,
    window: PlanWindow,
    plan: Option<CommittedPlan>,
    settled: u16,
}

impl Period {
    fn new(data: &IslandData, deck: u8, number: u8) -> Result<Self> {
        Ok(Self {
            number,
            window: data.planning_window(deck, number)?,
            plan: None,
            settled: 0,
        })
    }

    fn reached(self, points: u32) -> u16 {
        [self.window.target(), self.window.half()]
            .into_iter()
            .find(|&line| points >= u32::from(line))
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Construction {
    deck_id: u8,
    current: Option<Period>,
    facilities: [u16; 6],
    points: u32,
    tickets: u8,
    last_action: u8,
    senior_tickets_granted: bool,
    pending: Option<Assessment>,
    completed: Option<Assessment>,
}

impl IslandGame {
    /// 每个已建格最多五席，只有屋外训练格能触发友情。只用已知的设施、名册和评价加成。
    pub(super) fn max_island_development(&self) -> Result<u16> {
        let state = self.progress()?;
        let built = state.built();
        let active = |i: usize| built[i] != Facilities::INITIAL[i];
        let seats = 5 * (0..6).filter(|&i| active(i)).count();
        let shining = (0..5).any(|i| {
            active(i)
                && self.persons.iter().any(|p| {
                    p.person_type == PersonType::TeamCard
                        || (p.person_type == PersonType::Card && p.train_type == i as i32)
                })
        });
        let members = self
            .persons
            .iter()
            .filter(|p| p.card_id.is_some() || p.person_type == PersonType::Npc)
            .take(seats)
            .count();
        state.training_development(self.day()?, true, u8::try_from(members)?, shining)
    }
}

impl Construction {
    /// 训练成功的发展 Pt。实际结算与按设施容量计算的上界共用同一公式。
    pub(super) fn training_development(&self, day: u8, island: bool, count: u8, shining: bool) -> Result<u16> {
        if !(3..=60).contains(&day) {
            return Ok(0);
        }
        let bonus = self.bonuses().and_then(|b| b.development()).unwrap_or(0);
        let base = 60 + u32::from(count) * if island { 3 } else { 6 };
        let rate = 100 + u32::from(bonus) + 20 * u32::from(shining);
        Ok(u16::try_from(base * rate / 100)?)
    }

    /// 按塔克卡号和突破档初始化预算，未编入时使用零档。
    pub(super) fn from_deck(data: &IslandData, deck: &[SupportCard]) -> Result<(Self, Option<u32>)> {
        let mut matches = deck.iter().filter(|card| card.data.chara_id == 9049);
        let Some(card) = matches.next() else {
            return Ok((Self::new(data, 0)?, None));
        };
        ensure!(matches.next().is_none(), "卡组中重复编入塔克");
        // 离线卡表使用该突破档的满级面板。实机续跑须以帧内档位为准。
        let deck_id = match (card.card_id, card.rank) {
            (10128, 0..=4) => 1,
            (30257, 0..=2) => 2,
            (30257, 3..=4) => 3,
            _ => bail!("未知塔克卡片或突破档位 {}/{}", card.card_id, card.rank),
        };
        Ok((Self::new(data, deck_id)?, Some(card.card_id * 10 + card.rank)))
    }

    pub(super) fn new(data: &IslandData, deck_id: u8) -> Result<Self> {
        Ok(Self {
            deck_id,
            current: Some(Period::new(data, deck_id, 1)?),
            facilities: Facilities::INITIAL,
            points: 0,
            tickets: 0,
            last_action: 0,
            senior_tickets_granted: false,
            pending: None,
            completed: None,
        })
    }

    // 只供临时面板读取建设效果，不补发即时评价奖励。
    pub(super) fn set_panel_effects(
        &mut self,
        data: &IslandData,
        facilities: [u16; 6],
        last_result: Option<(u8, u8)>,
    ) -> Result<()> {
        data.upgrade_options(&facilities)?;
        self.completed = last_result
            .map(|(period, result)| data.assessment_by_result(period, result, 0))
            .transpose()?;
        self.facilities = facilities;
        Ok(())
    }

    pub(super) fn view(&self) -> ConstructionView {
        let resources = self.resources();
        ConstructionView {
            deck_id: self.deck_id,
            budget: self.current.map_or(0, |p| p.window.target()),
            points: resources.points,
            tickets: resources.tickets,
            facilities: self.facilities,
            plan: self
                .current
                .and_then(|p| p.plan)
                .map_or_else(Vec::new, |p| p.targets().to_vec()),
            settled: resources.settled,
            last_result: self.last_result(),
        }
    }

    pub(super) fn built(&self) -> [u16; 6] {
        self.facilities
    }

    /// 提取当前进度和库存，不展开已提交的建设计划。
    pub(super) fn resources(&self) -> Resources {
        Resources {
            points: self.points,
            settled: self.current.map_or(0, |p| p.settled),
            tickets: self.tickets,
        }
    }

    pub(super) fn last_result(&self) -> Option<(u8, u8)> {
        self.completed.map(|r| (r.period, r.result))
    }

    pub(super) fn bonuses(&self) -> Option<Bonuses> {
        self.completed.map(|evaluation| evaluation.bonuses)
    }

    pub(super) fn window(&self) -> Option<PlanWindow> {
        self.current.map(|p| p.window)
    }

    fn planning(&self, turn: u8) -> Result<Period> {
        let period = self.current.context("评价会已经全部结束")?;
        ensure!(self.pending.is_none(), "上一期评价尚未结算");
        ensure!(turn == period.window.planning_turn(), "T{turn} 不能提交建设计划");
        ensure!(period.plan.is_none(), "本期计划已经提交");
        Ok(period)
    }

    /// 校验规划窗口，按推演权重直构一份计划，未给出权重时枚举全部等价代表。
    pub(super) fn plans(&self, data: &IslandData, turn: u8, fast: Option<&PlanningWeights>) -> Result<PlanChoices> {
        let window = self.planning(turn)?.window;
        let (half, target) = (window.half(), window.target());
        if let Some(weights) = fast {
            let plan = BuildPlan::greedy(data, &self.facilities, half, target, weights)?;
            return Ok(PlanChoices::Greedy(plan));
        }
        let plans = BuildPlan::enumerate_unique(data, &self.facilities, half, target)?;
        ensure!(!plans.is_empty(), "本期没有可提交的计划");
        Ok(PlanChoices::All(plans))
    }

    /// 将一份可提交的计划映射到本窗口的等价代表。
    pub(super) fn representative(&self, data: &IslandData, turn: u8, plan: &BuildPlan) -> Result<BuildPlan> {
        let window = self.planning(turn)?.window;
        plan.compile(data, &self.facilities, window.target())?
            .representative(window.half())
    }

    /// 按当前规划窗口的实际进度线计算两次建设结果。
    pub(super) fn preview(&self, data: &IslandData, turn: u8, plan: &BuildPlan) -> Result<PlanPreview> {
        let window = self.planning(turn)?.window;
        plan.preview(data, &self.facilities, window)
    }

    pub(super) fn has_ticket(&self) -> bool {
        self.tickets > 0
    }

    /// 不领追加奖励时，扣除必赛所得后距下一条未过线的差额，以及届时是否有券。
    pub(super) fn next_ticket(&self, race_points: u32) -> Option<(u32, bool)> {
        let period = self.current?;
        let points = self.points.saturating_add(race_points);
        let line = [period.window.half(), period.window.target()]
            .into_iter()
            .map(u32::from)
            .find(|&line| line > points)?;
        // 设施没变时，实机可能无法确认前半线是否已发券。已有券仍须看满额线，
        // 空券则不把无法确认的前半线当作一张可用券。
        if !self.has_ticket() && period.reached(self.points) > period.settled {
            return None;
        }
        let held = self.has_ticket() || period.reached(points) > period.settled;
        Some((line - points, held))
    }

    pub(super) fn awaiting_action(&self, day: u8) -> bool {
        self.last_action + 1 == day
            && self.pending.is_none()
            && self
                .current
                .is_none_or(|p| day < p.window.first_turn() || (day <= p.window.check_point_turn() && p.plan.is_some()))
    }

    pub(super) fn commit(&mut self, data: &IslandData, turn: u8, plan: &BuildPlan) -> Result<()> {
        let mut period = self.planning(turn)?;
        period.plan = Some(plan.compile(data, &self.facilities, period.window.target())?);
        self.current = Some(period);
        Ok(())
    }

    pub(super) fn begin(&mut self, turn: u8) -> Result<bool> {
        match turn {
            41 => return self.settle(),
            65 if !self.senior_tickets_granted => {
                self.tickets = (self.tickets + 2).min(3);
                self.senior_tickets_granted = true;
            }
            73 => self.tickets = 0,
            _ => {}
        }
        Ok(false)
    }

    // 这里只记录本次行动的结果。过线后要等建设事件才升级设施与发券。
    pub(super) fn record(&mut self, turn: u8, gain: u16, spend: bool) -> Result<()> {
        ensure!(turn == self.last_action + 1, "T{turn} 重复行动或缺少上一回合");
        ensure!(self.pending.is_none(), "上一期评价尚未结算");
        if spend {
            ensure!(super::schedule::island_day(turn), "T{turn} 不能用券");
            ensure!(self.tickets > 0, "T{turn} 岛训券不足");
        }
        self.add_development(turn, gain)?;
        self.tickets -= u8::from(spend);
        self.last_action = turn;
        Ok(())
    }

    /// 赛后或外出后的独立事件只入账额外发展 Pt，不再消耗行动。
    pub(super) fn credit_event(&mut self, day: u8, gain: u16) -> Result<()> {
        ensure!(day == self.last_action && self.pending.is_none(), "行动后奖励时点无效");
        self.add_development(day, gain)
    }

    /// 待选事件只增加发展 Pt，行动前不推进日期，过线奖励仍由建设节点结算。
    pub(super) fn credit_online_event(&mut self, day: u8, gain: u16) -> Result<()> {
        if self.awaiting_action(day) {
            self.add_development(day, gain)
        } else {
            self.credit_event(day, gain)
        }
    }

    fn add_development(&mut self, turn: u8, gain: u16) -> Result<()> {
        if let Some(p) = self.current.filter(|p| turn >= p.window.first_turn()) {
            ensure!(turn <= p.window.check_point_turn(), "缺少上一期评价");
            ensure!(p.plan.is_some(), "本期尚未提交建设计划");
        } else {
            ensure!(gain == 0, "T{turn} 不能累积发展 Pt");
        }
        self.points = self.points.checked_add(u32::from(gain)).context("发展 Pt 溢出")?;
        Ok(())
    }

    pub(super) fn end(&mut self, turn: u8) -> Result<bool> {
        ensure!(self.last_action == turn, "T{turn} 缺少行动结算");
        if (37..=40).contains(&turn) {
            return Ok(false);
        }
        self.settle()
    }

    // 仅在新节点实际结算时返回 true。首项费用过高未建成时也会发券和建设奖励。
    fn settle(&mut self) -> Result<bool> {
        let Some(period) = &mut self.current else {
            return Ok(false);
        };
        let line = period.reached(self.points);
        if line > period.settled {
            let plan = period.plan.as_ref().context("建设时缺少已提交计划")?;
            plan.apply_through(line, &mut self.facilities);
            period.settled = line;
            self.tickets = 1;
            return Ok(true);
        }
        Ok(false)
    }

    /// 计算本期指定进度的评价结果，不切换窗口或发放奖励。
    pub(super) fn assessment(&self, data: &IslandData, points: u32) -> Result<Assessment> {
        let period = self.current.context("评价会已经全部结束")?;
        data.assessment(period.number, period.window.target(), points)
    }

    pub(super) fn checkpoint(&mut self, data: &IslandData, turn: u8) -> Result<()> {
        let p = self.current.context("不存在下一期评价")?;
        ensure!(turn == p.window.check_point_turn(), "T{turn} 不是本期评价回合");
        ensure!(self.last_action == turn && p.plan.is_some(), "缺少当期行动或计划");
        ensure!(p.settled == p.reached(self.points), "建设事件尚未处理");
        let evaluation = self.assessment(data, self.points)?;
        self.current = if p.number < 5 {
            Some(Period::new(data, self.deck_id, p.number + 1)?)
        } else {
            None
        };
        self.pending = Some(evaluation);
        Ok(())
    }

    pub(super) fn review(&mut self) -> Result<Assessment> {
        let result = self.pending.take().context("没有待结算的评价结果")?;
        self.points = 0;
        self.completed = Some(result);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[test]
    fn offline_tucker_band_follows_card_and_rank_in_any_slot() -> Result<()> {
        let dir = testing::data_dir();
        umaai_core::Data::init(&dir)?;
        let data = IslandData::load(&dir)?;
        let speed = SupportCard::new(302604)?;
        let plain = Construction::from_deck(&data, std::slice::from_ref(&speed))?;
        assert_eq!(plain, (Construction::new(&data, 0)?, None));
        let duplicate = [SupportCard::new(101284)?, SupportCard::new(302574)?];
        assert!(Construction::from_deck(&data, &duplicate).is_err());
        for (card, band) in [(101284, 1), (302572, 2), (302573, 3), (302574, 3)] {
            let tucker = SupportCard::new(card)?;
            let mut deck = [tucker, speed.clone()];
            let first = Construction::from_deck(&data, &deck)?;
            assert_eq!(first.0.deck_id, band);
            assert_eq!(first.1, Some(card));
            deck.reverse();
            assert_eq!(first, Construction::from_deck(&data, &deck)?);
        }
        Ok(())
    }

    #[test]
    fn held_ticket_is_refreshed_only_when_a_new_line_settles() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let mut state = Construction::new(&data, 3)?;
        let plan = BuildPlan::ordered(&[10610, 10110, 10210])?;
        for turn in 1..=2 {
            assert!(state.record(turn, 1, false).is_err());
            state.record(turn, 0, false)?;
            state.end(turn)?;
        }
        state.commit(&data, 3, &plan)?;
        let before = state.clone();
        assert!(state.record(3, 200, true).is_err());
        assert_eq!(state, before);
        state.record(3, 200, false)?;
        assert_eq!(state.tickets, 0);
        state.end(3)?;
        assert_eq!(state.tickets, 1);
        state.record(4, 199, false)?;
        state.end(4)?;
        assert_eq!(state.tickets, 1);
        assert_eq!(state.facilities[0], 10100);
        state.record(5, 1, false)?;
        state.end(5)?;
        assert_eq!(state.tickets, 1);
        assert_eq!(state.facilities[0], 10110);
        state.record(6, 0, true)?;
        state.end(6)?;
        state.end(6)?;
        assert_eq!(state.tickets, 0);
        assert!(state.record(6, 0, false).is_err());
        Ok(())
    }

    #[test]
    fn deferred_build_survives_multiple_camp_turns() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let mut state = Construction::new(&data, 3)?;
        state.current = Some(Period::new(&data, 3, 4)?);
        state.last_action = 36;
        state.facilities = [10132, 10220, 10310, 10410, 10500, 10630];
        let plan = BuildPlan::ordered(&[10142, 10231, 10320, 10420, 10510])?;
        state.commit(&data, 36, &plan)?;
        for turn in 37..=40 {
            state.record(turn, 101, false)?;
            state.end(turn)?;
            assert_eq!(state.tickets, 0);
            assert_eq!(state.facilities[0], 10132);
        }
        state.begin(41)?;
        assert_eq!(state.view().settled, 300);
        assert_eq!(state.facilities, [10142, 10231, 10310, 10410, 10500, 10630]);
        state.record(41, 0, true)?;
        state.end(41)?;
        state.begin(41)?;
        assert_eq!(state.tickets, 0);
        Ok(())
    }

    #[test]
    fn final_half_line_uses_400_of_444_and_unbuilt_targets_expire() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let mut state = Construction::new(&data, 3)?;
        state.current = Some(Period::new(&data, 3, 5)?);
        state.last_action = 48;
        state.facilities = [10142, 10242, 10342, 10442, 10520, 10630];
        let plan = BuildPlan::ordered(&[10452, 10152, 10252, 10532])?;
        state.commit(&data, 48, &plan)?;
        for turn in 49..=60 {
            state.record(turn, 37, false)?;
            state.end(turn)?;
        }
        let before = state.view();
        assert_eq!((before.points, before.settled), (444, 400));
        assert_eq!(before.facilities, [10152, 10242, 10342, 10452, 10520, 10630]);
        state.checkpoint(&data, 60)?;
        assert_eq!(state.points, 444);
        assert!(state.view().plan.is_empty());
        assert_eq!(state.review()?.recovery, 0);
        let after = state.clone();
        assert!(state.review().is_err());
        assert!(state.commit(&data, 60, &plan).is_err());
        assert_eq!(state, after);
        assert_eq!(state.facilities, before.facilities);
        assert_eq!(state.view().last_result, Some((5, 1)));
        Ok(())
    }

    #[test]
    fn senior_bonus_is_once_only_and_ura_discards_leftovers() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        for held in 0..=1 {
            let mut state = Construction::new(&data, 3)?;
            state.current = None;
            state.last_action = 60;
            state.tickets = held;
            for turn in 61..=78 {
                state.begin(turn)?;
                state.begin(turn)?;
                let expected = match turn {
                    61..=64 => held,
                    65..=72 => held + 2,
                    _ => 0,
                };
                assert_eq!(state.tickets, expected, "T{turn}");
                let before = state.clone();
                assert!(state.record(turn, 1, false).is_err());
                if !(65..=72).contains(&turn) {
                    assert!(state.record(turn, 0, true).is_err());
                }
                assert_eq!(state, before);
                state.record(turn, 0, false)?;
                state.end(turn)?;
            }
        }
        Ok(())
    }
}
