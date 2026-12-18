//! 发展 Pt、建设、牵绊与岛训券的机会价值。

use anyhow::{Context, Result};
use umasim::game::{FriendOutState, Game};

use super::Board;
use crate::data::PlanWindow;
use crate::game::BuildPlan;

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

    pub(super) fn plan(&self, plan: &BuildPlan) -> Result<f64> {
        let preview = self.game.plan_preview(plan)?;
        let mut score = 0.0;
        // 按槽位累加，前半和满额建成状态相同的计划取得完全相同的分数。
        for (slot, target) in preview.target.into_iter().enumerate() {
            let from = self.state.facilities[slot];
            if from == target {
                continue;
            }
            let early = preview.half[slot] == target;
            let gain = self.facility(slot, target) - self.facility(slot, from);
            score += gain * if early { 1.2 } else { 1.0 };
        }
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

    pub(super) fn development(&self, gain: u16, spend: bool) -> Result<f64> {
        let held = self.state.tickets;
        let after = held.checked_sub(u8::from(spend)).context("没有可用的岛训券")?;
        let Some(window) = self.state.window else {
            return Ok(self.stock(after) - self.stock(held));
        };
        let before = self.state.points;
        let points = before.checked_add(u32::from(gain)).context("发展 Pt 溢出")?;
        let mut score = self.progress(window, points)? - self.progress(window, before)?;
        let next = [window.half(), window.target()]
            .into_iter()
            .find(|&line| line > self.state.settled);
        // 到线刷新至一张，按本次推进量逐步计入补券价值。已持券时避免重复计入。
        if let Some(line) = next {
            let line = u32::from(line);
            let gap = line.saturating_sub(points);
            let refresh = approach(gap) - approach(line.saturating_sub(before));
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
        assert!(held > board.weights.ticket_weight && held <= 1.5 * board.weights.ticket_weight);
        assert_eq!(board.development(0, true)?, -held);
        let mut previous = held;
        for day in 61..=73 {
            board.day = day;
            board.later_ticket_days = 72_u8.saturating_sub(day);
            let price = board.stock(1);
            assert!(price <= previous && previous - price <= held / 8.0);
            previous = price;
        }
        assert_eq!(previous, 0.0);
        Ok(())
    }
}
