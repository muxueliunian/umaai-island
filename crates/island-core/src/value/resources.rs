//! 发展 Pt、建设、牵绊与岛训券的机会价值。

use anyhow::{Context, Result};
use umasim::game::{FriendOutState, Game};

use super::Board;
use crate::data::PlanWindow;
use crate::game::{BuildPlan, TicketEffect};

// 以一次普通训练约 85 Pt 为过渡带，越接近节点，已经计入的收益越多。
fn approach(missing: u32) -> f64 {
    let fraction = 1.0 - (f64::from(missing) / 85.0).min(1.0);
    fraction * fraction * (3.0 - 2.0 * fraction)
}

impl Board<'_> {
    pub(super) fn resources(&self) -> Result<f64> {
        let mut score = 0.0;
        for (slot, person) in self.game.persons().iter().take(self.game.deck().len()).enumerate() {
            score += self.bond(slot, person.friendship)?;
        }
        if self.game.friend.card_id.is_some() {
            let progress = match self.game.friend.out_state {
                FriendOutState::BeforeUnlock => 20.0,
                FriendOutState::AfterUnlock => {
                    let used = self.game.friend.out_used.iter().filter(|&&done| done).count();
                    50.0 + 10.0 * used as f64
                }
                _ => 0.0,
            };
            score += progress * self.weights.tucker_weight * self.horizon();
        }
        for (slot, state) in self.state.facilities.into_iter().enumerate() {
            score += self.facility(slot, state);
        }
        if let Some(window) = self.state.window {
            score += self.progress(window, self.state.points)?;
        }
        Ok(score + self.stock(self.state.tickets))
    }

    fn bond(&self, slot: usize, points: i32) -> Result<f64> {
        let person = self.game.persons().get(slot).context("牵绊对象越界")?;
        let tucker = person.card_id.is_some() && person.card_id == self.game.friend.card_id;
        let (threshold, weight) = if tucker {
            (60, self.weights.tucker_weight)
        } else if self.game.deck().get(slot).is_some_and(|card| card.card_type < 5) {
            (80, self.weights.bond_weight)
        } else {
            (80, self.weights.bond_weight * 0.2)
        };
        let value = f64::from(points.min(threshold)) + 0.08 * f64::from((points - threshold).max(0));
        Ok(value * weight * (self.horizon() * 1.6).min(1.0))
    }

    pub(super) fn bond_gain(&self, slot: usize, gain: i32) -> Result<f64> {
        let old = self.game.persons().get(slot).context("牵绊对象越界")?.friendship;
        let charm = if gain > 0 && self.game.uma().flags.aijiao { 2 } else { 0 };
        let after = old.saturating_add(gain).saturating_add(charm).clamp(0, 100);
        Ok(self.bond(slot, after)? - self.bond(slot, old)?)
    }

    fn facility(&self, slot: usize, state: u16) -> f64 {
        self.weights.facility_weight * self.horizon() * self.planning.facility(slot, state)
    }

    // 与训练表 Outdoor::read 的 Lv5 副属性顺序一致。海之家不参与此映射。
    const SECONDARY: [usize; 5] = [2, 3, 1, 2, 0];

    fn secondary_value(&self, slot: usize, target: u16, window: PlanWindow) -> f64 {
        let missing = 5 - target / 10 % 10;
        let later = (60 - window.check_point_turn()) / 12;
        if missing > u16::from(later) {
            return 0.0;
        }
        let axis = Self::SECONDARY[slot];
        let room = self.margins[axis].taper(self.game.uma().five_status[axis]);
        // 每期只能升一级。按本期预算估算还需占用多少期的额度。
        // 未分支时按较省的路线估计，本能每级多一格，末级另需一格。
        let cells = missing * (1 + u16::from(target % 10 == 1)) + u16::from(missing > 0);
        let commitment = f64::from(cells * 100) / f64::from(window.target());
        self.weights.status_weights[axis] * room / (1.0 + commitment)
    }

    pub(super) fn plan(&self, plan: &BuildPlan) -> Result<f64> {
        let preview = self.game.plan_preview(plan)?;
        let window = self.state.window.context("缺少建设窗口")?;
        let periods = 1 + (60 - window.check_point_turn()) / 12;
        // 前半建成可多享受两条线之间的进度区间，满额后两类设施都持续生效。
        let lead = f64::from(window.target() - window.half()) / f64::from(window.target()) / f64::from(periods);
        let mut score = 0.0;
        for (slot, target) in preview.target.into_iter().enumerate() {
            let from = self.state.facilities[slot];
            if from == target {
                continue;
            }
            let timing = if preview.half[slot] == target { 1.0 + lead } else { 1.0 };
            let mut gain = self.planning.facility(slot, target) - self.planning.facility(slot, from);
            if slot < Self::SECONDARY.len() {
                let room = self.margins[slot].taper(self.game.uma().five_status[slot]);
                // 本能在分支后的每次升级都增加主属性基础值。海之家提供全局收益。
                if target % 10 == 1 {
                    gain += self.weights.status_weights[slot];
                }
                gain *= room;
                // 提前建成只影响本期生效的副属性，不提前兑现以后几期的升级。
                let secondary = self.secondary_value(slot, target, window);
                if target / 10 % 10 == 5 {
                    gain += secondary;
                } else {
                    score += secondary;
                }
            }
            score += gain * timing;
        }
        score *= self.weights.facility_weight * self.horizon();
        Ok(score - self.weights.development_weight * f64::from(preview.remaining))
    }

    // 用距评价会的剩余行动次数折算每回合所需进度，临近评价时保留跨线收益。
    fn progress(&self, window: PlanWindow, points: u32) -> Result<f64> {
        let end = window.check_point_turn();
        let remaining = f64::from(end.saturating_sub(self.day.max(window.first_turn())) + 1);
        let half = u32::from(window.half());
        let target = u32::from(window.target());
        let missing = target.saturating_sub(points);
        let pace = f64::from(missing) / remaining;
        let pressure = (pace / 85.0).min(2.0);
        let gap = f64::from(missing) * (0.55 + 0.55 * pressure) + 0.2 * f64::from(half.saturating_sub(points));
        let milestone = 350.0 * approach(missing) / remaining - 30.0 * (1.0 - approach(half.saturating_sub(points)));
        let recovery = self.game.review_recovery(points)?;
        Ok(self.weights.development_weight * (milestone - gap) + self.recover(i32::from(recovery)))
    }

    fn stock(&self, tickets: u8) -> f64 {
        // 第五期逐步为合宿后的用券机会留出半张券的溢价。末期随剩余可用日线性回落。
        let price = match self.day {
            73.. => 0.0,
            65..=72 => 1.5 * f64::from(self.later_ticket_days + 1) / 8.0,
            61..=64 => 1.5,
            day => 1.0 + 0.5 * f64::from(day.saturating_sub(48)) / 12.0,
        };
        f64::from(tickets) * price * self.weights.ticket_weight
    }

    // 两项共有技能 Pt +3。补券时机已知时，只计一次库存差，避免叠加普通行动的近线估值。
    pub(super) fn outing_development(&self, gain: u16, ticket: TicketEffect) -> Result<f64> {
        let change = match ticket {
            TicketEffect::Wasted => return Ok(-self.stock(1)),
            TicketEffect::Earlier => self.stock(1),
            TicketEffect::Unchanged => 0.0,
        };
        let window = self.state.window.context("塔克外出追加奖励缺少建设窗口")?;
        let (_, progress) = self.progress_gain(window, gain)?;
        Ok(progress + change)
    }

    fn progress_gain(&self, window: PlanWindow, gain: u16) -> Result<(u32, f64)> {
        let before = self.state.points;
        let after = before.checked_add(u32::from(gain)).context("发展 Pt 溢出")?;
        Ok((after, self.progress(window, after)? - self.progress(window, before)?))
    }

    pub(super) fn development(&self, gain: u16, spend: bool) -> Result<f64> {
        let held = self.state.tickets;
        let after = held.checked_sub(u8::from(spend)).context("没有可用的岛训券")?;
        let Some(window) = self.state.window else {
            return Ok(self.stock(after) - self.stock(held));
        };
        let (points, mut score) = self.progress_gain(window, gain)?;
        let next = [window.half(), window.target()]
            .into_iter()
            .find(|&line| line > self.state.settled);
        // 到线刷新至一张，按本次推进量逐步计入补券价值。已持券时避免重复计入。
        if let Some(line) = next {
            let line = u32::from(line);
            let gap = line.saturating_sub(points);
            let refresh = approach(gap) - approach(line.saturating_sub(self.state.points));
            if spend {
                score += self.stock(1) * (0.5 * refresh - (f64::from(gap) / 180.0).min(1.0));
            } else if held == 0 {
                score += self.stock(1) * refresh;
            }
        } else if spend {
            // 满额后不再刷新，持券机会成本已包含第五期的留券溢价。
            score -= self.stock(1);
        }
        Ok(score)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::test_game;
    use crate::{IslandTrainer, IslandValue, Stage};
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    #[test]
    fn planned_secondary_matches_both_routes_and_respects_capacity() -> Result<()> {
        let data = crate::IslandData::load(crate::testing::data_dir())?;
        let final_window = data.planning_window(0, 5)?;
        let game = test_game()?;
        let value = IslandValue::default();
        let mut board = value.action_board(&game)?;
        for (slot, axis) in Board::SECONDARY.into_iter().enumerate() {
            for route in [1, 2] {
                let mut states = crate::data::Facilities::INITIAL;
                states[slot] += 50 + route;
                assert_eq!(data.effects(&states, 3101, 0)?.bonus[axis], 1);
                let target = states[slot];
                assert!(board.secondary_value(slot, target, final_window) > 0.0);
                let available = board.margins[axis].available;
                board.margins[axis].available = game.uma().five_status[axis];
                assert_eq!(board.secondary_value(slot, target, final_window), 0.0);
                board.margins[axis].available = available;
            }
        }
        Ok(())
    }

    #[test]
    fn planned_secondary_needs_enough_windows_and_competes_for_budget() -> Result<()> {
        let data = crate::IslandData::load(crate::testing::data_dir())?;
        let game = test_game()?;
        let value = IslandValue::default();
        let board = value.action_board(&game)?;
        let tight = data.planning_window(0, 3)?;
        let ample = data.planning_window(3, 3)?;
        let late = data.planning_window(3, 4)?;
        let potential = board.secondary_value(0, 10131, tight);
        assert!(potential > 0.0);
        assert!(board.secondary_value(0, 10132, tight) > potential);
        assert!(board.secondary_value(0, 10131, ample) > potential);
        assert_eq!(board.secondary_value(0, 10131, late), 0.0);
        Ok(())
    }

    #[test]
    fn progress_is_monotone_across_both_lines_and_overflow() -> Result<()> {
        let game = test_game()?;
        let value = IslandValue::default();
        let mut board = value.action_board(&game)?;
        let window = board.state.window.context("缺少一期窗口")?;
        for day in [window.first_turn(), window.check_point_turn()] {
            board.day = day;
            let mut last = board.progress(window, 0)?;
            for points in 1..=u32::from(window.target()) + 100 {
                let next = board.progress(window, points)?;
                assert!(next >= last, "T{day} {points} Pt");
                if [window.half(), window.target()].contains(&(points as u16)) {
                    assert!(next - last < 5.0, "节点不应一次计入整笔奖励");
                }
                last = next;
            }
        }
        Ok(())
    }

    #[test]
    fn ticket_premium_is_bounded_and_decays_to_expiry() -> Result<()> {
        let mut game = test_game()?;
        let mut rng = StdRng::seed_from_u64(7);
        while game.turn() != 59 || game.stage() != Stage::Train.into() {
            game.run_stage(&IslandTrainer::default(), &mut rng)?;
            assert!(game.next());
        }
        let value = IslandValue::default();
        let mut board = value.action_board(&game)?;
        let window = board.state.window.context("缺少第五期窗口")?;
        board.state.points = u32::from(window.target());
        board.state.settled = window.target();
        board.state.tickets = 1;
        let held = board.stock(1);
        assert_eq!(held, 1.5 * board.weights.ticket_weight);
        assert_eq!(board.development(0, true)?, -held);
        for day in 61..=73 {
            board.day = day;
            board.later_ticket_days = 72_u8.saturating_sub(day);
            let fraction = f64::from((73 - day).min(8)) / 8.0;
            assert_eq!(board.stock(1), 1.5 * fraction * board.weights.ticket_weight, "T{day}");
        }
        Ok(())
    }
}
