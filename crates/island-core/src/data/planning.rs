//! 按卡组档位和期次关联建设计划与两个建设节点。回合均使用游戏内的一基编号。

use anyhow::{Result, anyhow, ensure};
use serde::Deserialize;

const PERIODS: usize = 5;
const WINDOWS: usize = 4 * PERIODS;

/// 四种卡组档位各自的五期建设计划。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PlanTables")]
pub struct Plans([PlanWindow; WINDOWS]);

/// 一期建设的规划时点、有效行动区间和两条发展 Pt 进度线。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanWindow {
    planning_turn: u8,
    first_turn: u8,
    check_point_turn: u8,
    half: u16,
    target: u16,
}

impl Plans {
    pub(crate) const FIRST_DAY: u8 = 3;

    fn planning_day(period: u8) -> u8 {
        if period == 1 {
            Self::FIRST_DAY
        } else {
            (period - 1) * 12
        }
    }

    // 所有预算档位共用同一份时点约束，逐行载入时核对。
    pub(crate) fn planning_days() -> impl Iterator<Item = (u8, u8)> {
        (1..=PERIODS as u8).map(|period| (period, Self::planning_day(period)))
    }

    /// 按协议档位 0–3 和期次 1–5 查询建设计划，越界时返回错误。
    pub fn get(&self, deck_id: u8, period: u8) -> Result<&PlanWindow> {
        Ok(&self.0[window_index(deck_id, period)?])
    }
}

fn window_index(deck_id: u8, period: u8) -> Result<usize> {
    ensure!(deck_id <= 3, "planning 的 deck_id 越界，实际为 {deck_id}");
    ensure!((1..=5).contains(&period), "planning 的期次越界，实际为 {period}");
    Ok(usize::from(deck_id) * PERIODS + usize::from(period - 1))
}

impl PlanWindow {
    /// 提交本期建设计划的回合。首期在行动前，后四期在上期评价后。
    pub fn planning_turn(&self) -> u8 {
        self.planning_turn
    }

    /// 首次能为本期累积发展 Pt 的行动回合。
    pub fn first_turn(&self) -> u8 {
        self.first_turn
    }

    /// 本期最后一次行动及随后评价会所在的回合。
    pub fn check_point_turn(&self) -> u8 {
        self.check_point_turn
    }

    /// 前半建设节点要求的发展 Pt。
    pub fn half(&self) -> u16 {
        self.half
    }

    /// 建设预算，同时是满额建设节点要求的发展 Pt。
    pub fn target(&self) -> u16 {
        self.target
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanTables {
    planning: Vec<PlanRow>,
    gain_training_pt: Vec<GateRow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanRow {
    id: u16,
    deck_id: u8,
    check_point_type: u8,
    planning_turn: u8,
    check_point_turn: u8,
    target_pt: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GateRow {
    id: u16,
    deck_id: u8,
    turn_min: u8,
    turn_max: u8,
    gain_shima_training_pt: u16,
}

impl TryFrom<PlanTables> for Plans {
    type Error = anyhow::Error;

    fn try_from(mut rows: PlanTables) -> Result<Self> {
        super::check_ids("planning", rows.planning.iter().map(|row| row.id), WINDOWS)?;
        super::check_ids(
            "gain_training_pt",
            rows.gain_training_pt.iter().map(|row| row.id),
            WINDOWS * 2,
        )?;
        rows.planning
            .sort_unstable_by_key(|row| (row.deck_id, row.check_point_type));
        rows.gain_training_pt
            .sort_unstable_by_key(|row| (row.deck_id, row.turn_min, row.turn_max, row.gain_shima_training_pt));

        let (pairs, _) = rows.gain_training_pt.as_chunks::<2>();
        let mut windows = Vec::with_capacity(WINDOWS);
        for (index, (plan, gates)) in rows.planning.iter().zip(pairs).enumerate() {
            ensure!(
                window_index(plan.deck_id, plan.check_point_type)? == index,
                "planning 第 {} 行对应的档位或期次重复、缺失",
                plan.id
            );
            windows.push(plan.window(gates)?);
        }
        Ok(Self(
            windows.try_into().map_err(|_| anyhow!("建设计划与进度线数量不匹配"))?,
        ))
    }
}

impl PlanRow {
    fn window(&self, gates: &[GateRow; 2]) -> Result<PlanWindow> {
        let end = self.check_point_type * 12;
        let planning = Plans::planning_day(self.check_point_type);
        let first = planning + u8::from(self.check_point_type > 1);
        ensure!(
            self.planning_turn == planning && self.check_point_turn == end,
            "planning 第 {} 行应在 T{planning} 规划、T{end} 评价",
            self.id
        );
        for gate in gates {
            ensure!(
                (gate.deck_id, gate.turn_min, gate.turn_max) == (self.deck_id, first, end),
                "gain_training_pt 第 {} 行与 planning 第 {} 行的档位或有效回合不符",
                gate.id,
                self.id
            );
        }

        let half = gates[0].gain_shima_training_pt;
        let target = gates[1].gain_shima_training_pt;
        // 当前版本前半线等于总格数折半后向下取整。仅在载入时核对，运行时使用表内节点。
        ensure!(
            target == self.target_pt && target.is_multiple_of(100) && half > 0 && half == target / 200 * 100,
            "planning 第 {} 行预算 {} 与建设节点 {half}/{target} 不匹配",
            self.id,
            self.target_pt
        );
        Ok(PlanWindow {
            planning_turn: self.planning_turn,
            first_turn: gates[0].turn_min,
            check_point_turn: self.check_point_turn,
            half,
            target,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_planning_and_action_turns() -> Result<()> {
        let data = crate::IslandData::load(crate::testing::data_dir())?;
        let plans = data.plans();
        for (period, planning, first, end, half, target) in [
            (1, 3, 3, 12, 200, 400),
            (2, 12, 13, 24, 200, 500),
            (3, 24, 25, 36, 300, 600),
            (4, 36, 37, 48, 300, 600),
            (5, 48, 49, 60, 400, 800),
        ] {
            let window = plans.get(3, period)?;
            let turns = (window.planning_turn(), window.first_turn(), window.check_point_turn());
            assert_eq!(turns, (planning, first, end));
            assert_eq!((window.half(), window.target()), (half, target));
            assert_eq!(plans.get(1, period)?, plans.get(2, period)?);
        }
        assert_eq!(plans.get(0, 5)?.target(), 600);
        assert_eq!(plans.get(1, 5)?.target(), 700);
        for (deck, period) in [(0, 0), (0, 6), (4, 1), (255, 255)] {
            assert!(plans.get(deck, period).is_err());
        }
        Ok(())
    }

    #[test]
    fn rejects_inconsistent_windows_and_gates() -> Result<()> {
        let mut assets = crate::data::assets()?;
        let plans = assets["plans"].take();
        for (table, field, value) in [
            ("planning", "deck_id", 4),
            ("planning", "check_point_type", 0),
            ("planning", "planning_turn", 2),
            ("planning", "check_point_turn", 13),
            ("planning", "target_pt", 350),
            ("gain_training_pt", "turn_min", 12),
            ("gain_training_pt", "turn_max", 13),
            ("gain_training_pt", "gain_shima_training_pt", 900),
            ("gain_training_pt", "gain_shima_training_pt", 150),
            ("gain_training_pt", "extra", 1),
        ] {
            let mut invalid = plans.clone();
            invalid[table][0][field] = value.into();
            assert!(serde_json::from_value::<Plans>(invalid).is_err(), "{table}.{field}");
        }
        let mut duplicate = plans;
        let id = duplicate["planning"][1]["id"].take();
        duplicate["planning"][1] = duplicate["planning"][0].clone();
        duplicate["planning"][1]["id"] = id;
        assert!(serde_json::from_value::<Plans>(duplicate).is_err());
        Ok(())
    }
}
