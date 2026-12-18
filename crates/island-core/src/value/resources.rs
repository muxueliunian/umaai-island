//! 发展 Pt、建设、牵绊与岛训券的机会价值。

use anyhow::{Context, Result};
use umasim::game::{FriendOutState, Game};

use super::Board;
use crate::data::PlanWindow;
use crate::game::BuildPlan;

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

    // 首级开通参训位置；海之家首级提供屋内席位，后续覆盖全队。分支价值按卡组擅长位和灵感偏好调整。
    fn facility(&self, slot: usize, state: u16) -> f64 {
        let level = f64::from(state / 10 % 10);
        if level == 0.0 {
            return 0.0;
        }
        let value = if slot == 5 {
            6.0 + 3.2 * (level - 1.0)
        } else {
            let matching = f64::from(self.game.card_type_count[slot]);
            let branch = match state % 10 {
                1 => 0.55 * (level - 2.0),
                2 => self.weights.hint_weight * (level - 2.0),
                _ => 0.0,
            };
            (2.0 + 0.8 * (level - 1.0) + branch) * (1.0 + 0.25 * matching) * self.weights.status_weights[slot]
        };
        self.weights.facility_weight * self.horizon() * value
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
        let milestone = if missing == 0 {
            350.0 / remaining
        } else if points < half {
            -30.0
        } else {
            0.0
        };
        let recovery = self.game.review_recovery(points)?;
        Ok(self.weights.development_weight * (milestone - gap) + self.recover(i32::from(recovery)))
    }

    fn stock(&self, tickets: u8) -> f64 {
        let price = match self.day {
            73.. => 0.0,
            65..=72 => 1.0 + f64::from(self.later_ticket_days) * 0.55,
            61..=64 => 5.0,
            _ => 1.0,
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
        // 新节点只刷新到一张。若本次消耗能立即补回，或即将被下一次过线覆盖，则降低用券成本。
        if let Some(line) = next {
            let gap = f64::from(u32::from(line).saturating_sub(points));
            if gap == 0.0 {
                score += self.stock(1) - self.stock(held);
                if spend {
                    score += 0.5 * self.weights.ticket_weight;
                }
            } else if spend {
                score -= self.stock(1) * (gap / 180.0).min(1.0);
            }
        } else if spend {
            // 第五期满额后不再刷新，留券与 T65 的两张赠券叠加。此前跨期可等下一窗前半线补券。
            let reserve = if window.check_point_turn() == 60 { 10.0 } else { 1.0 };
            score -= reserve * self.stock(1);
        }
        Ok(score)
    }
}
