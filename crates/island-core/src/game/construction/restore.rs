//! 还原稳定决策点上已生效的建设、评价与库存。不会重放任何结算事件。

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use super::{BuildPlan, CommittedPlan, Construction, Period};
use crate::IslandData;
use crate::data::Assessment;

#[cfg(test)]
mod tests;

/// 已锁定计划中的一项。建成后仍保留提交时的起点和优先级。
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanEntry {
    /// 从 1 开始的施工顺序。
    pub priority: u8,
    /// 设施编号 101 至 106。
    pub facility_id: u16,
    /// 提交时的设施状态。
    pub prev_state_id: u16,
    /// 本期计划建成的完整状态。
    pub target_state_id: u16,
}

/// 已结算的评价会记录。
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckPoint {
    /// 评价期次 1 至 5。
    pub period: u8,
    /// 已生效的档位，1 为好评，2 为大好评。
    pub result_state: u8,
}

/// 行动、规划或待选事件的建设事实。后四次规划使用评价奖励已入账的新一期状态。
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConstructionInput {
    /// 当前期次。T1 起为第一期，T61 起无建设期。
    pub period: Option<u8>,
    /// 速、耐、力、根、智、海之家的已建成状态。
    pub facilities: [u16; 6],
    /// 本期实际发展 Pt，包含已溢出的部分。
    pub pioneer_pt: u32,
    /// 本期预算，五期结束后为零。
    pub planning_cost: u32,
    /// 实际岛训券库存。合宿中也须保留，T73 起清零。
    pub tickets: Option<u8>,
    /// 当前计划的全部项目。提交前或全部评价完成后为空。
    pub active_plan: Vec<PlanEntry>,
    /// 全部已生效的评价结果，期次连续且不重复。
    pub check_points: Vec<CheckPoint>,
    /// 本期前半线和满额线，五期结束后为两个零。
    pub gain_shima_training_pt_array: Vec<u32>,
    /// 已结算的最高进度线。缺省时按时点、发展 Pt 和已建设施核对，行动后无法唯一确定时仅用基策。
    pub settled: Option<u16>,
}

/// 规划面板上的一条直接升级边。
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LegalUpgrade {
    /// 设施编号 101 至 106。
    pub facility_id: u16,
    /// 当前设施状态。
    pub current_state_id: u16,
    /// 升级后的完整状态，包含分支。
    pub target_state_id: u16,
    /// 本次升级所需的发展 Pt。
    pub cost: u32,
}

/// 当前规划窗口、预算和未筛选的全部直接升级边。
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanningInput {
    /// 待提交的期次。
    pub period: u8,
    /// 本期完整预算。
    pub planning_cost: u32,
    /// 六项设施的全部可选升级，顺序不限。
    pub legal_upgrades: Vec<LegalUpgrade>,
}

impl PlanningInput {
    fn check_graph(&self, data: &IslandData, facilities: &[u16; 6]) -> Result<()> {
        let options = data.upgrade_options(facilities)?;
        let count: usize = options.iter().map(|edges| edges.len()).sum();
        ensure!(self.legal_upgrades.len() == count, "规划面板应有 {count} 条升级边");
        for (&from, edges) in facilities.iter().zip(options) {
            for edge in edges {
                let expected = LegalUpgrade {
                    facility_id: from / 100,
                    current_state_id: from,
                    target_state_id: edge.target(),
                    cost: u32::from(edge.cost()),
                };
                ensure!(self.legal_upgrades.contains(&expected), "缺少正确的升级边 {expected:?}");
            }
        }
        Ok(())
    }

    /// 核对面板与当前设施的升级图，并按提交规则检查中选计划的直接边、唯一性、费用与余额。
    pub fn validate_plan(&self, plan: &BuildPlan, data: &IslandData, facilities: &[u16; 6]) -> Result<()> {
        self.check_graph(data, facilities)?;
        plan.compile(data, facilities, self.planning_cost.try_into()?)?;
        Ok(())
    }
}

impl ConstructionInput {
    // 每期每项设施最多升一级。第 n 期提交时最多已完成 n−1 次升级。
    fn check_opening(states: &[u16; 6], number: u8) -> Result<()> {
        for &state in states {
            ensure!(
                state / 10 % 10 < u16::from(number),
                "第 {number} 期开始时不可能已建成设施状态 {state}"
            );
        }
        Ok(())
    }

    // 用完整评价表校验过去各期，仅保留最后一期的持续效果。
    fn completed(&self, data: &IslandData, count: u8) -> Result<Option<Assessment>> {
        ensure!(
            self.check_points.len() == usize::from(count),
            "应有 {count} 期已结算评价"
        );
        let mut completed = None;
        for period in 1..=count {
            let row = self
                .check_points
                .iter()
                .find(|row| row.period == period)
                .with_context(|| format!("缺少第 {period} 期评价"))?;
            completed = Some(data.assessment_by_result(period, row.result_state, 0)?);
        }
        Ok(completed)
    }

    // 累计费用必须从期初状态定价。当额度连第一项也付不起时，已结算节点仍然有效。
    fn locked_plan(&self, data: &IslandData, period: Period) -> Result<(CommittedPlan, [u16; 6])> {
        ensure!((1..=6).contains(&self.active_plan.len()), "缺少完整锁定计划或项目过多");
        let mut start = self.facilities;
        let mut rows = Vec::with_capacity(self.active_plan.len());
        for entry in &self.active_plan {
            ensure!(
                entry.prev_state_id / 100 == entry.facility_id && entry.target_state_id / 100 == entry.facility_id,
                "锁定计划的设施编号与状态不符"
            );
            let state = start
                .iter_mut()
                .find(|state| **state / 100 == entry.facility_id)
                .context("锁定计划包含未知设施")?;
            *state = entry.prev_state_id;
            rows.push((entry.priority, entry.target_state_id));
        }
        Self::check_opening(&start, period.number)?;
        let plan = BuildPlan::from_priorities(&rows)?.compile(data, &start, period.window.target())?;
        Ok((plan, start))
    }

    // 行动后的发展 Pt 可能已经过线，但建设事件尚未发生。相同设施也可能对应不同的发券与灵感进度。
    fn match_prefix(
        &self,
        period: &mut Period,
        plan: CommittedPlan,
        start: [u16; 6],
        day: u8,
        after_action: bool,
    ) -> Result<bool> {
        let reached = if (37..=40).contains(&day) {
            0
        } else {
            period.reached(self.pioneer_pt)
        };
        let required = if after_action { self.settled } else { Some(reached) };
        let mut matching = [0, period.window.half(), period.window.target()]
            .into_iter()
            .filter(|&line| line <= reached && required.is_none_or(|value| value == line))
            .filter(|&line| {
                let mut built = start;
                plan.apply_through(line, &mut built);
                built == self.facilities
            });
        // 多解时仅保留可确认的最低结算线，不允许依此局面续跑。
        period.settled = matching.next().context("已建设施、已结算线与锁定计划的结算前缀不符")?;
        period.plan = Some(plan);
        Ok(matching.next().is_some())
    }

    fn tickets_at(&self, day: u8, after_action: bool) -> Result<u8> {
        let range = match day {
            65 if after_action => 1..=3,
            1..=3 | 73..=78 => 0..=0,
            4..=64 => 0..=1,
            65 => 2..=3,
            _ => 0..=3,
        };
        let tickets = match self.tickets {
            Some(value) => value,
            None if !(4..=72).contains(&day) => 0,
            None => bail!("T{day} 缺少实际岛训券库存"),
        };
        ensure!(range.contains(&tickets), "T{day} 岛训券库存 {tickets} 越界");
        Ok(tickets)
    }

    fn restore_period(
        &self,
        data: &IslandData,
        deck_id: u8,
        day: u8,
        planning: Option<&PlanningInput>,
        after_action: bool,
    ) -> Result<(Option<Period>, bool)> {
        data.upgrade_options(&self.facilities)?;
        let Some(number) = self.period else {
            ensure!(
                self.planning_cost == 0 && self.gain_shima_training_pt_array == [0, 0],
                "五期评价后预算和建设进度线须清零"
            );
            ensure!(
                self.pioneer_pt == 0 && self.active_plan.is_empty(),
                "五期评价后仍有建设进度或计划"
            );
            return Ok((None, false));
        };
        let mut period = Period::new(data, deck_id, number)?;
        let window = period.window;
        let target = u32::from(window.target());
        ensure!(self.planning_cost == target, "第 {number} 期建设预算应为 {target}");
        ensure!(
            self.gain_shima_training_pt_array == [u32::from(window.half()), target],
            "第 {number} 期建设进度线与卡组档位不符"
        );
        if day < window.first_turn() || (day == window.first_turn() && !after_action) {
            ensure!(self.pioneer_pt == 0, "本期首次行动前发展 Pt 应为零");
        }
        if let Some(input) = planning {
            ensure!(
                input.period == number && input.planning_cost == target,
                "规划期次或预算与建设窗口不符"
            );
            input.check_graph(data, &self.facilities)?;
        }
        if planning.is_some() || day < window.first_turn() {
            ensure!(self.active_plan.is_empty(), "规划提交前不得带入锁定计划");
            Self::check_opening(&self.facilities, number)?;
            return Ok((Some(period), false));
        }
        let (plan, start) = self.locked_plan(data, period)?;
        let ambiguous = self.match_prefix(&mut period, plan, start, day, after_action)?;
        Ok((Some(period), ambiguous))
    }
}

impl Construction {
    /// 用已建局的卡组档位校验并原子替换决策点的建设状态。不会补发过去的建设或评价奖励。
    pub(in crate::game) fn restore(
        &mut self,
        data: &IslandData,
        day: u8,
        input: &ConstructionInput,
        planning: Option<&PlanningInput>,
    ) -> Result<()> {
        self.restore_at(data, day, input, planning, false).map(|_| ())
    }

    /// 还原行动后、评价会前的建设状态。返回 true 表示无法唯一确定已结算线。
    pub(in crate::game) fn restore_after_action(
        &mut self,
        data: &IslandData,
        day: u8,
        input: &ConstructionInput,
    ) -> Result<bool> {
        self.restore_at(data, day, input, None, true)
    }

    fn restore_at(
        &mut self,
        data: &IslandData,
        day: u8,
        input: &ConstructionInput,
        planning: Option<&PlanningInput>,
        after_action: bool,
    ) -> Result<bool> {
        ensure!((1..=78).contains(&day), "建设回合越界");
        let last_action = if let Some(offer) = planning {
            let window = data.planning_window(self.deck_id, offer.period)?;
            ensure!(day == window.planning_turn(), "T{day} 与规划窗口不符");
            // 首期规划后在当天行动，后四次规划已经完成当天行动。
            window.first_turn() - 1
        } else {
            day - 1
        };
        let count = (last_action / 12).min(5);
        ensure!(input.period == (count < 5).then_some(count + 1), "T{day} 建设期次不符");
        let (current, ambiguous) = input.restore_period(data, self.deck_id, day, planning, after_action)?;
        let settled = current.map_or(0, |period| period.settled);
        ensure!(
            input.settled.is_none_or(|value| value == settled),
            "T{day} 已结算线应为 {settled}"
        );
        *self = Self {
            deck_id: self.deck_id,
            current,
            facilities: input.facilities,
            points: input.pioneer_pt,
            tickets: input.tickets_at(day, after_action)?,
            last_action: if after_action { day } else { last_action },
            senior_tickets_granted: day >= 65,
            pending: None,
            completed: input.completed(data, count)?,
        };
        Ok(ambiguous)
    }
}
