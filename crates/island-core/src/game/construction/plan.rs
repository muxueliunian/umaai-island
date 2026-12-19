//! 建设计划按提交顺序定价，建设节点按本期累计费用结算。

use anyhow::{Context, Result, bail, ensure};

use crate::IslandData;
use crate::config::PlanningWeights;
use crate::data::{PlanWindow, Upgrade};

/// 计划过线后的完整设施状态和提交时未使用的预算。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlanPreview {
    /// 只达到前半线时的六项设施。
    pub(crate) half: [u16; 6],
    /// 达到满额线时的六项设施。
    pub(crate) target: [u16; 6],
    /// 费用锁定后的剩余发展 Pt。
    pub(crate) remaining: u16,
}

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
    #[cfg(test)]
    pub(super) fn enumerate(data: &IslandData, states: &[u16; 6], budget: u16) -> Result<Vec<BuildPlan>> {
        let mut options = PlanOptions {
            slots: data.upgrade_options(states)?,
        };
        let mut plans = Vec::new();
        let prefix = Self { targets: [0; 6], len: 0 };
        options.extend(prefix, budget, &mut plans)?;
        Ok(plans)
    }

    /// 按设施槽位直接选前半建成、满额建成或跳过，每对建成状态只生成字典序首项。
    pub(in crate::game) fn enumerate_unique(
        data: &IslandData,
        states: &[u16; 6],
        half: u16,
        target: u16,
    ) -> Result<Vec<Self>> {
        ensure!(half < target, "前半建设节点必须低于满额线");
        let mut options = PlanOptions {
            slots: data.upgrade_options(states)?,
        };
        let mut plans = Vec::new();
        options.combinations(0, Partition::default(), half, target, &mut plans)?;
        plans.sort_unstable_by(|a, b| a.targets().cmp(b.targets()));
        Ok(plans)
    }

    /// 每轮选剩余额度内收益最高的升级，同分保留编号较小者。最多六轮，不枚举计划。
    pub(in crate::game) fn greedy(
        data: &IslandData,
        states: &[u16; 6],
        half: u16,
        target: u16,
        weights: &PlanningWeights,
    ) -> Result<Self> {
        ensure!(half < target, "前半建设节点必须低于满额线");
        let mut options = data.upgrade_options(states)?;
        let mut split = Partition::default();
        let mut remaining = target;
        let mut early = 0;
        for _ in 0..options.len() {
            let mut best = None;
            let mut highest = f64::NEG_INFINITY;
            for (slot, edges) in options.iter().enumerate() {
                let before = weights.facility(slot, states[slot]);
                for edge in *edges {
                    if edge.cost() > remaining {
                        continue;
                    }
                    let gain = weights.facility(slot, edge.target()) - before;
                    // 每槽每期仅可升一次，按一个基础格加实际费用折算，兼顾升级机会与预算。
                    let priority = gain / (100.0 + f64::from(edge.cost()));
                    ensure!(priority.is_finite(), "设施升级收益超出范围");
                    if priority > highest {
                        highest = priority;
                        best = Some((slot, *edge));
                    }
                }
            }
            let Some((slot, edge)) = best else {
                break;
            };
            options[slot] = &[];
            remaining -= edge.cost();
            if target - remaining <= half {
                early += edge.cost();
                split.early[slot] = edge.target();
            } else {
                split.late[slot] = (edge.target(), edge.cost());
            }
            if remaining == 0 {
                break;
            }
        }
        split.representative(half - early).context("本期没有可提交的计划")
    }

    pub(super) fn compile(&self, data: &IslandData, states: &[u16; 6], budget: u16) -> Result<CommittedPlan> {
        Ok(self.price(data, states, budget)?.0)
    }

    /// 用提交时的定价和节点结算规则预览一份完整计划。
    pub(super) fn preview(&self, data: &IslandData, states: &[u16; 6], window: PlanWindow) -> Result<PlanPreview> {
        let (plan, remaining) = self.price(data, states, window.target())?;
        let mut half = *states;
        plan.apply_through(window.half(), &mut half);
        let mut target = half;
        plan.apply_through(window.target(), &mut target);
        Ok(PlanPreview { half, target, remaining })
    }

    fn price(&self, data: &IslandData, states: &[u16; 6], budget: u16) -> Result<(CommittedPlan, u16)> {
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
        Ok((CommittedPlan { plan: *self, steps }, remaining))
    }
}

// 设施编号按槽位递增。后半的第一项必须跨过前半剩余额度，其余顺序不影响两次建设。
#[derive(Clone, Copy, Default)]
struct Partition {
    early: [u16; 6],
    late: [(u16, u16); 6],
}

impl Partition {
    fn representative(&self, left: u16) -> Option<BuildPlan> {
        let mut targets = [0; 6];
        let mut len = 0;
        for &target in &self.early {
            if target != 0 {
                targets[len] = target;
                len += 1;
            }
        }
        let first = self.late.iter().find(|&&(_, cost)| cost > left);
        if let Some(&(crossing, _)) = first {
            targets[len] = crossing;
            len += 1;
            for &(target, _) in &self.late {
                if target != 0 && target != crossing {
                    targets[len] = target;
                    len += 1;
                }
            }
        } else if self.late.iter().any(|&(target, _)| target != 0) {
            return None;
        }
        (len > 0).then_some(BuildPlan { targets, len: len as u8 })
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

    fn combinations(
        &mut self,
        slot: usize,
        split: Partition,
        half: u16,
        remaining: u16,
        plans: &mut Vec<BuildPlan>,
    ) -> Result<()> {
        if slot == self.slots.len() || remaining == 0 {
            if self.required_slot(remaining).is_none()
                && let Some(plan) = split.representative(half)
            {
                plans.push(plan);
            }
            return Ok(());
        }
        // 跳过的槽保留在可选表中，叶端按剩余预算检查能否提前提交。
        self.combinations(slot + 1, split, half, remaining, plans)?;
        let edges = std::mem::take(&mut self.slots[slot]);
        for edge in edges {
            let Some(left) = remaining.checked_sub(edge.cost()) else {
                continue;
            };
            if let Some(early_left) = half.checked_sub(edge.cost()) {
                let mut next = split;
                next.early[slot] = edge.target();
                self.combinations(slot + 1, next, early_left, left, plans)?;
            }
            let mut next = split;
            next.late[slot] = (edge.target(), edge.cost());
            self.combinations(slot + 1, next, half, left, plans)?;
        }
        self.slots[slot] = edges;
        Ok(())
    }

    #[cfg(test)]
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
    /// 用提交时锁定的累计费用恢复两批建成目标。
    pub(super) fn representative(&self, half: u16) -> Result<BuildPlan> {
        let mut split = Partition::default();
        let mut prior = 0;
        let mut early = 0;
        for (&target, step) in self.targets().iter().zip(&self.steps) {
            let slot = usize::from(step.slot);
            if step.cumulative <= half {
                split.early[slot] = target;
                early = step.cumulative;
            } else {
                split.late[slot] = (target, step.cumulative - prior);
            }
            prior = step.cumulative;
        }
        split.representative(half - early).context("计划无法映射到建设节点")
    }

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
    use std::collections::BTreeMap;

    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::super::{Construction, Period};
    use super::*;
    use crate::data::Facilities;
    use crate::game::{IslandGame, Stage, TurnOutcome, test_game};
    use crate::testing;

    fn weights() -> PlanningWeights {
        PlanningWeights::new(&Default::default(), &[0; 7])
    }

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

    fn compare_node_rewards(
        root: &IslandGame,
        original: BuildPlan,
        representative: BuildPlan,
        direct: bool,
    ) -> Result<()> {
        let window = root.progress()?.window().context("缺少建设窗口")?;
        let first = match window.first_turn() {
            37 => 41,
            49 => 50,
            day => day,
        };
        let mut left = root.clone();
        let mut right = root.clone();
        left.choose_plan(&original)?;
        right.choose_plan(&representative)?;
        let mut actual = StdRng::seed_from_u64(97);
        let mut expected = actual.clone();
        let half = window.half();
        let gains = if direct {
            [window.target(), 0]
        } else {
            [half, window.target() - half]
        };
        for (day, gain) in [first, first + 1].into_iter().zip(gains) {
            let previous = actual.clone();
            for (game, rng) in [(&mut left, &mut actual), (&mut right, &mut expected)] {
                game.base.turn = i32::from(day) - 1;
                game.outcome = TurnOutcome::Ready;
                game.progress_mut()?.record(day, gain, false)?;
                game.end_events(day, rng)?;
                let state = game.progress()?;
                assert_eq!(state.tickets, 1);
                let line = if day == first && !direct { half } else { window.target() };
                assert_eq!(state.current.context("缺少本期计划")?.settled, line);
            }
            assert_eq!(actual, expected);
            assert_eq!(actual != previous, gain != 0);
            assert_eq!(left.progress()?.facilities, right.progress()?.facilities);
            assert_eq!(left.hints, right.hints);
            assert_eq!(left.base, right.base);
        }
        Ok(())
    }

    #[test]
    fn unique_plans_match_first_order_and_node_rewards_in_every_window() -> Result<()> {
        let mut game = test_game()?;
        let data = game.data.clone();
        // 从第四期已提交清单恢复第五期实际起点。耐力选本能或熟练会改变下一次升级费用。
        let fourth = [10132, 10220, 10310, 10410, 10500, 10630];
        let fifth = |stamina| -> Result<[u16; 6]> {
            let mut states = fourth;
            let budget = data.plans().get(3, 4)?.target();
            BuildPlan::ordered(&[10142, stamina, 10320, 10420, 10510])?
                .compile(&data, &states, budget)?
                .apply_through(budget, &mut states);
            Ok(states)
        };
        let recorded = fifth(10231)?;
        let alternate = fifth(10232)?;
        assert_eq!(recorded, [10142, 10231, 10320, 10420, 10510, 10630]);
        assert_eq!(alternate, [10142, 10232, 10320, 10420, 10510, 10630]);
        assert_eq!(data.facilities().cost(recorded[1], 10241)?, 200);
        assert_eq!(data.facilities().cost(alternate[1], 10242)?, 100);
        let cases = [
            (1, Facilities::INITIAL, 180, 70),
            (2, [10110, 10210, 10300, 10400, 10500, 10610], 180, 50),
            (3, [10120, 10220, 10300, 10400, 10500, 10620], 768, 185),
            (4, fourth, 240, 24),
            (5, recorded, 480, 68),
            (5, alternate, 480, 51),
            (5, [10120, 10220, 10320, 10420, 10520, 10600], 14280, 1445),
        ];
        for (number, states, count, classes) in cases {
            let period = Period::new(&data, 3, number)?;
            let window = period.window;
            let (half, target) = (window.half(), window.target());
            game.stage = Stage::Plan;
            game.base.turn = i32::from(window.planning_turn()) - 1;
            let mut construction = Construction::new(&data, 3)?;
            construction.current = Some(period);
            construction.facilities = states;
            construction.last_action = match window.first_turn() {
                37 => 40,
                49 => 49,
                day => day - 1,
            };
            game.construction = Some(construction);

            let before = game.clone();
            let budget = u32::from(target);
            assert_eq!(game.review_recovery(budget)?, 0);
            assert_eq!(game.review_recovery(budget + 80)?, if number == 5 { 10 } else { 8 });
            let full = checked_plans(&data, &states, target)?;
            let unique = BuildPlan::enumerate_unique(&data, &states, half, target)?;
            let mut representatives = BTreeMap::new();
            let mut expected = Vec::new();
            for &plan in &full {
                let committed = plan.compile(&data, &states, target)?;
                let mut early = states;
                committed.apply_through(half, &mut early);
                let mut final_states = early;
                committed.apply_through(target, &mut final_states);
                let mut direct = states;
                committed.apply_through(target, &mut direct);
                assert_eq!(final_states, direct);
                let preview = game.plan_preview(&plan)?;
                assert_eq!((preview.half, preview.target), (early, direct));
                let last = committed.steps[plan.targets().len() - 1];
                assert_eq!(preview.remaining, target - last.cumulative);
                let first = *representatives.entry((early, final_states)).or_insert_with(|| {
                    expected.push(plan);
                    plan
                });
                assert_eq!(game.representative_plan(&plan)?, first);
                if plan != first {
                    compare_node_rewards(&game, plan, first, false)?;
                    compare_node_rewards(&game, plan, first, true)?;
                }
            }
            assert_eq!(unique, expected);
            assert_eq!(game, before);
            println!(
                "第{number}期 {states:?} {half}/{target} Pt：{} → {}",
                full.len(),
                unique.len()
            );
            assert_eq!((full.len(), representatives.len()), (count, classes));
            assert!(unique.contains(&BuildPlan::greedy(&data, &states, half, target, &weights())?));
            if states == recorded || states == alternate {
                // 每种满额状态各自对应多少个可实现的前半状态。两条路线的全排列数恰好相同。
                let mut by_final = BTreeMap::new();
                for (_, final_states) in representatives.keys() {
                    *by_final.entry(*final_states).or_insert(0) += 1;
                }
                let mut sizes: Vec<_> = by_final.into_values().collect();
                sizes.sort_unstable();
                if states == recorded {
                    assert_eq!(sizes, [6, 6, 6, 6, 6, 12, 12, 14]);
                } else {
                    assert_eq!(sizes, [11, 12, 14, 14]);
                    // 前半花 300 Pt。10242 只花 100，必须先选能跨线的 10331。
                    let plan = BuildPlan::ordered(&[10520, 10152, 10331, 10432, 10242])?;
                    let first = game.representative_plan(&plan)?;
                    assert_eq!(first.targets(), [10152, 10520, 10331, 10242, 10432]);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn greedy_is_a_legal_representative_at_every_budget() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        for deck in 0..=3 {
            let mut states = Facilities::INITIAL;
            for number in 1..=5 {
                let window = data.plans().get(deck, number)?;
                let (half, target) = (window.half(), window.target());
                let greedy = BuildPlan::greedy(&data, &states, half, target, &weights())?;
                let compiled = greedy.compile(&data, &states, target)?;
                assert_eq!(greedy, compiled.representative(half)?);
                compiled.apply_through(target, &mut states);
            }
        }
        Ok(())
    }

    #[test]
    fn greedy_follows_deck_status_and_skilled_preferences() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let states = [10120, 10220, 10320, 10420, 10520, 10630];
        let mut trainer = crate::IslandTrainerConfig {
            skilled_weight: 0.0,
            ..Default::default()
        };
        for slot in 0..5 {
            let mut counts = [0; 7];
            counts[slot] = 3;
            let weights = PlanningWeights::new(&trainer, &counts);
            let plan = BuildPlan::greedy(&data, &states, 200, 400, &weights)?;
            let first = plan.targets()[0];
            assert_eq!(first, states[slot] + 11);
            assert_eq!(data.facilities().cost(states[slot], first)?, 200);
            assert_eq!(plan, plan.compile(&data, &states, 400)?.representative(200)?);
        }
        trainer.status_weights[4] = 2.0;
        trainer.skilled_weight = 1.0;
        let weights = PlanningWeights::new(&trainer, &[0; 7]);
        let plan = BuildPlan::greedy(&data, &states, 100, 300, &weights)?;
        assert_eq!(plan.targets()[0], 10532);
        assert_eq!(plan, plan.compile(&data, &states, 300)?.representative(100)?);
        Ok(())
    }

    #[test]
    #[ignore = "批量对拍 800 Pt 窗口的快速计划"]
    fn greedy_plan_batch_at_800_points() -> Result<()> {
        use std::hint::black_box;

        let data = IslandData::load(testing::data_dir())?;
        let states = [10120, 10220, 10320, 10420, 10520, 10600];
        let window = data.plans().get(3, 5)?;
        let (half, target) = (window.half(), window.target());
        let trainer = crate::IslandTrainerConfig {
            skilled_weight: 0.0,
            ..Default::default()
        };
        let weights = PlanningWeights::new(&trainer, &[1, 0, 0, 1, 3, 1, 0]);
        let expected = BuildPlan::ordered(&[10531, 10610, 10131, 10431])?;
        assert_eq!(
            expected,
            expected.compile(&data, &states, target)?.representative(half)?
        );
        for _ in 0..1_000_000 {
            let plan = BuildPlan::greedy(black_box(&data), black_box(&states), half, target, &weights)?;
            assert_eq!(black_box(plan), expected);
        }
        Ok(())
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
        assert_eq!(BuildPlan::enumerate_unique(&data, &states, 100, 300)?, plans);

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
        assert!(BuildPlan::enumerate_unique(&data, &states, 400, 800)?.is_empty());
        assert!(BuildPlan::greedy(&data, &states, 400, 800, &weights()).is_err());
        assert!(BuildPlan::enumerate(&data, &Facilities::INITIAL, 0)?.is_empty());
        states.swap(0, 1);
        assert!(BuildPlan::enumerate(&data, &states, 0).is_err());
        states.swap(0, 1);
        states[0] = 10130;
        assert!(BuildPlan::enumerate(&data, &states, 0).is_err());
        assert!(BuildPlan::enumerate_unique(&data, &states, 100, 300).is_err());
        assert!(BuildPlan::greedy(&data, &states, 100, 300, &weights()).is_err());
        Ok(())
    }
}
