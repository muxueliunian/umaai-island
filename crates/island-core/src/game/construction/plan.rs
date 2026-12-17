//! 建设计划按提交顺序定价，建设节点按本期累计费用结算。

use anyhow::{Context, Result, bail, ensure};

use crate::IslandData;
use crate::data::Upgrade;

/// 一期建设计划的目标状态，按建设先后排列。提交时再按当期设施和预算校验。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildPlan {
    targets: [u16; 6],
    len: u8,
}

// 实录按提交顺序保存目标，解析时与手动提交共用长度和编号校验。
impl<'de> serde::Deserialize<'de> for BuildPlan {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let targets = Vec::<u16>::deserialize(input)?;
        Self::ordered(&targets).map_err(serde::de::Error::custom)
    }
}

impl BuildPlan {
    /// 接收 1 至 6 个按建设顺序排列的非零目标状态编号。
    pub fn ordered(targets: &[u16]) -> Result<Self> {
        ensure!((1..=6).contains(&targets.len()), "建设计划应包含 1 至 6 项");
        ensure!(!targets.contains(&0), "建设目标编号不能为零");
        let mut plan = Self {
            targets: [0; 6],
            len: targets.len() as u8,
        };
        plan.targets[..targets.len()].copy_from_slice(targets);
        Ok(plan)
    }

    /// 从任意顺序的（优先级，目标状态）恢复建设顺序。优先级须从 1 连续且不重复。
    pub fn from_priorities(rows: &[(u8, u16)]) -> Result<Self> {
        let mut targets = [0; 6];
        let ordered = targets.get_mut(..rows.len()).context("建设计划超过 6 项")?;
        for &(priority, target) in rows {
            let index = usize::from(priority).checked_sub(1).context("建设优先级从 1 开始")?;
            let item = ordered.get_mut(index).context("建设优先级不连续")?;
            ensure!(*item == 0, "建设优先级 {priority} 重复");
            *item = target;
        }
        Self::ordered(ordered)
    }

    /// 按建设顺序返回计划内的目标状态。
    pub fn targets(&self) -> &[u16] {
        &self.targets[..usize::from(self.len)]
    }

    /// 按目标状态编号的字典序列出所有可提交的非空计划，保留路线与建设顺序。
    pub(super) fn enumerate(data: &IslandData, states: &[u16; 6], budget: u16) -> Result<Vec<BuildPlan>> {
        let mut options = PlanOptions {
            slots: data.upgrade_options(states)?,
        };
        let mut plans = Vec::new();
        let prefix = Self { targets: [0; 6], len: 0 };
        options.extend(prefix, budget, &mut plans)?;
        Ok(plans)
    }

    pub(super) fn compile(&self, data: &IslandData, states: &[u16; 6], budget: u16) -> Result<CommittedPlan> {
        let mut options = PlanOptions {
            slots: data.upgrade_options(states)?,
        };
        let mut steps = [Step::default(); 6];
        let mut remaining = budget;
        for (&target, step) in self.targets().iter().zip(&mut steps) {
            let (slot, cost) = options
                .slots
                .iter()
                .enumerate()
                .find_map(|(slot, edges)| {
                    let edge = edges.iter().find(|edge| edge.target() == target)?;
                    Some((slot, edge.cost()))
                })
                .with_context(|| format!("目标 {target} 无法直接升级或同一设施重复选择"))?;
            remaining = remaining
                .checked_sub(cost)
                .with_context(|| format!("建设目标 {target} 需要 {cost} Pt，剩余 {remaining} Pt"))?;
            options.slots[slot] = &[];
            *step = Step {
                slot: slot as u8,
                cumulative: budget - remaining,
            };
        }

        if let Some(slot) = options.required_slot(remaining) {
            bail!("剩余 {remaining} Pt，设施状态 {} 仍可继续选择", states[slot]);
        }
        Ok(CommittedPlan { plan: *self, steps })
    }
}

// 同一期每项设施至多升级一次。已选和满级设施都不再提供升级。
struct PlanOptions<'a> {
    slots: [&'a [Upgrade]; 6],
}

impl PlanOptions<'_> {
    // 仅当某个未选设施的所有路线均可负担时，必须继续选择。
    fn required_slot(&self, remaining: u16) -> Option<usize> {
        self.slots
            .iter()
            .position(|edges| !edges.is_empty() && edges.iter().all(|edge| edge.cost() <= remaining))
    }

    fn extend(&mut self, prefix: BuildPlan, remaining: u16, plans: &mut Vec<BuildPlan>) -> Result<()> {
        // 可以提前提交时，继续选较便宜的路线也合法。
        if prefix.len > 0 && (remaining == 0 || self.required_slot(remaining).is_none()) {
            plans.push(prefix);
        }
        if remaining == 0 {
            return Ok(());
        }
        for slot in 0..self.slots.len() {
            let edges = std::mem::take(&mut self.slots[slot]);
            for edge in edges {
                let Some(left) = remaining.checked_sub(edge.cost()) else {
                    continue;
                };
                let mut next = prefix;
                let index = usize::from(next.len);
                *next.targets.get_mut(index).context("建设计划超过 6 项")? = edge.target();
                next.len += 1;
                self.extend(next, left, plans)?;
            }
            self.slots[slot] = edges;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Step {
    slot: u8,
    cumulative: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CommittedPlan {
    plan: BuildPlan,
    steps: [Step; 6],
}

impl CommittedPlan {
    pub(super) fn targets(&self) -> &[u16] {
        self.plan.targets()
    }

    // limit 取已达节点的进度线。费用按提交时的状态锁定，重复结算同一前缀不再升级。
    pub(super) fn apply_through(&self, limit: u16, states: &mut [u16; 6]) {
        for (&target, step) in self.targets().iter().zip(&self.steps) {
            if step.cumulative > limit {
                break;
            }
            states[usize::from(step.slot)] = target;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Facilities;
    use crate::testing;

    #[test]
    fn priority_restores_construction_order() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let plan = BuildPlan::from_priorities(&[(2, 10110), (3, 10310), (1, 10610)])?;
        assert_eq!(plan.targets(), [10610, 10110, 10310]);
        let mut states = Facilities::INITIAL;
        let committed = plan.compile(&data, &states, 400)?;
        committed.apply_through(200, &mut states);
        assert_eq!(states, [10100, 10200, 10300, 10400, 10500, 10610]);
        committed.apply_through(400, &mut states);
        assert_eq!(states, [10110, 10200, 10310, 10400, 10500, 10610]);

        for priority in [0, 1, 3] {
            assert!(BuildPlan::from_priorities(&[(1, 10110), (priority, 10210)]).is_err());
        }
        assert!(BuildPlan::ordered(&[]).is_err());
        assert!(BuildPlan::ordered(&[10110; 7]).is_err());
        Ok(())
    }

    #[test]
    fn only_affordable_branch_may_be_skipped() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let mut states = [10120, 10242, 10352, 10452, 10552, 10630];
        let plan = BuildPlan::ordered(&[10252])?;
        plan.compile(&data, &states, 300)?;
        BuildPlan::ordered(&[10252, 10132])?.compile(&data, &states, 300)?;
        assert!(plan.compile(&data, &states, 400).is_err());
        states[0] = 10132;
        assert!(plan.compile(&data, &states, 300).is_err());
        for targets in [[10252, 10141], [10252, 10252], [10252, 10152]] {
            assert!(BuildPlan::ordered(&targets)?.compile(&data, &states, 400).is_err());
        }
        let locked = BuildPlan::ordered(&[10252, 10142])?;
        locked.compile(&data, &states, 300)?;
        assert!(locked.compile(&data, &states, 200).is_err());
        states.swap(2, 3);
        assert!(locked.compile(&data, &states, 300).is_err());
        Ok(())
    }

    #[test]
    fn construction_never_skips_a_costly_item() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let initial = [10110, 10210, 10300, 10400, 10500, 10610];
        let mut states = initial;
        let plan = BuildPlan::ordered(&[10620, 10120, 10220])?.compile(&data, &states, 500)?;
        plan.apply_through(200, &mut states);
        assert_eq!(states, initial);

        let mut states = [10142, 10242, 10342, 10442, 10520, 10630];
        let window = data.plans().get(3, 5)?;
        let plan = BuildPlan::ordered(&[10452, 10152, 10252, 10532])?.compile(&data, &states, window.target())?;
        assert_eq!(window.half(), 400);
        plan.apply_through(window.half(), &mut states);
        plan.apply_through(window.half(), &mut states);
        assert_eq!(states, [10152, 10242, 10342, 10452, 10520, 10630]);
        plan.apply_through(window.target(), &mut states);
        assert_eq!(states, [10152, 10252, 10342, 10452, 10532, 10630]);
        Ok(())
    }

    fn checked_plans(data: &IslandData, states: &[u16; 6], budget: u16) -> Result<Vec<BuildPlan>> {
        let plans = BuildPlan::enumerate(data, states, budget)?;
        for pair in plans.windows(2) {
            assert!(pair[0].targets() < pair[1].targets(), "重复或乱序 {pair:?}");
        }
        for plan in &plans {
            assert_eq!(BuildPlan::ordered(plan.targets())?, *plan);
            plan.compile(data, states, budget)?;
        }
        Ok(plans)
    }

    #[test]
    fn first_window_counts_keep_distinct_orders() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        for (budget, expected) in [(300, 70), (400, 180)] {
            let plans = checked_plans(&data, &Facilities::INITIAL, budget)?;
            assert_eq!(plans.len(), expected);
        }
        Ok(())
    }

    #[test]
    fn early_submission_keeps_affordable_extensions_and_both_routes() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let mut states = [10120, 10220, 10352, 10452, 10552, 10630];
        let plans = checked_plans(&data, &states, 300)?;
        let expected: &[&[u16]] = &[
            &[10131],
            &[10131, 10232],
            &[10132, 10231],
            &[10132, 10232],
            &[10231],
            &[10231, 10132],
            &[10232, 10131],
            &[10232, 10132],
        ];
        assert_eq!(plans.iter().map(BuildPlan::targets).collect::<Vec<_>>(), expected);

        states[0] = 10132;
        let plans = checked_plans(&data, &states, 300)?;
        assert_eq!(plans.len(), 4);
        assert!(plans.iter().all(|plan| plan.targets().contains(&10142)));
        Ok(())
    }

    #[test]
    fn five_independent_branches_keep_all_orders_and_prefixes() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let states = [10120, 10220, 10320, 10420, 10520, 10600];
        let plans = checked_plans(&data, &states, 800)?;
        // 六项的最高费用都是 200。未全选时必须花掉 700 或 800，全选时至多一项走本能。
        let mut counts = [0; 7];
        for plan in plans {
            counts[plan.targets().len()] += 1;
        }
        assert_eq!(counts, [0, 0, 0, 0, 65 * 24, 70 * 120, 6 * 720]);
        Ok(())
    }

    #[test]
    fn invalid_states_fail_even_if_no_upgrade_is_affordable() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let mut states = [10152, 10252, 10352, 10452, 10552, 10630];
        assert!(BuildPlan::enumerate(&data, &states, 800)?.is_empty());
        assert!(BuildPlan::enumerate(&data, &Facilities::INITIAL, 0)?.is_empty());
        states.swap(0, 1);
        assert!(BuildPlan::enumerate(&data, &states, 0).is_err());
        states.swap(0, 1);
        states[0] = 10130;
        assert!(BuildPlan::enumerate(&data, &states, 0).is_err());
        Ok(())
    }
}
