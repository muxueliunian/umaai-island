//! 塔克事件按游戏回合推进。同训固有和事件分别登记，落位时才合并擅长率。

use anyhow::{Context, Result, bail, ensure};
use rand::Rng;
use umaai_core::gamedata::{ActionValue, EventChoice, EventData};
use umasim::game::{FriendOutState, Game, PersonType, SupportCard};

use super::IslandGame;
use crate::config::TuckerChoices;
use crate::game::TicketEffect;

#[cfg(test)]
mod tests;

const UNLOCK: u32 = 809049004;
const NEW_YEAR: u32 = 809049021;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TuckerRepeat {
    Miss,
    Raised,
    Steady,
}

fn event(id: u32, name: &str) -> EventData {
    // 塔克使用本剧本的奖励与已配置选项，通用友人表属于其他剧本。
    EventData {
        id,
        name: name.into(),
        choices: vec![vec![EventChoice::default()]],
        ..Default::default()
    }
}

fn draw_repeat(repeat: u8, great: u8, mut draw: impl FnMut() -> u8) -> TuckerRepeat {
    if draw() >= repeat {
        TuckerRepeat::Miss
    } else if draw() < great {
        TuckerRepeat::Raised
    } else {
        TuckerRepeat::Steady
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Specialty {
    // 仅在实际与塔克同训时按卡组槽位记录，不能用岛训练的全队牵绊名单代替。
    shared: Option<[u8; 6]>,
    event: u8,
}

/// 待处理的训练后事件与相邻两回合的临时擅长率。外出进度和牵绊由引擎自持。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::game) struct Tucker {
    queued: Option<usize>,
    active: Specialty,
    next: Specialty,
    finished: bool,
}

struct Outing {
    step: usize,
    reward: Reward,
    development: Option<u16>,
}

impl Outing {
    fn hint(&self) -> Option<(u8, u8)> {
        match self.step {
            1 => Some((1, 2)),
            4 => Some((2, 3)),
            _ => None,
        }
    }
}

/// 一日的塔克临时擅长率，均按百分数传入。
#[derive(Debug, Clone, Default, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TuckerEffect {
    /// 按编组槽位记录的同训固有。
    pub shared: [u8; 6],
    /// 全体普通卡的事件加成。
    pub event: u8,
}

impl Tucker {
    pub(in crate::game) fn install_effects(&mut self, active: &TuckerEffect, next: &TuckerEffect) {
        let convert = |value: &TuckerEffect| Specialty {
            shared: (value.shared != [0; 6]).then_some(value.shared),
            event: value.event,
        };
        self.active = convert(active);
        self.next = convert(next);
    }

    fn shared_bonus(card: &SupportCard, unlocked: bool) -> Result<u8> {
        match (card.card_id, card.data.unique_effect_param.as_slice()) {
            (10128, _) => Ok(0),
            (30257, _) if !unlocked => Ok(0),
            (30257, &[122, 19, value, ..]) => Ok(u8::try_from(value)?),
            _ => bail!("塔克同训固有缺少擅长率参数"),
        }
    }

    fn outing(day: u8, level: u8, used: &[bool], choices: &TuckerChoices) -> Result<Outing> {
        let step = used.iter().take_while(|&&done| done).count();
        ensure!(used.len() == 5 && !used[step..].contains(&true), "塔克外出段数不连续");
        let reward = Reward::outing(step, choices.recover_on_third)?;
        let development = Self::outing_extra(day, level, choices.gain_development[step]);
        Ok(Outing { step, reward, development })
    }

    // 完整外出和单独的追加事件按同一实际等级、同一时窗取值。
    fn outing_extra(day: u8, level: u8, gain_development: bool) -> Option<u16> {
        if !(8..=60).contains(&day) {
            return None;
        }
        let gain = if level >= 41 { 80 } else { 30 };
        Some(if gain_development { gain } else { 0 })
    }
}

// 五维、技能 Pt 和回复量是卡面倍率生效前的数值。体力上限、干劲和牵绊不乘倍率。
struct Reward {
    stats: [i32; 6],
    vital: i32,
    max_vital: i32,
    motivation: i32,
    friendship: i32,
    specialty: u8,
}

impl Reward {
    const BASE: Self = Self {
        stats: [0; 6],
        vital: 0,
        max_vital: 0,
        motivation: 1,
        friendship: 5,
        specialty: 0,
    };

    fn outing(step: usize, recover_on_third: bool) -> Result<Self> {
        Ok(match step {
            0 => Self {
                stats: [0, 35, 0, 0, 0, 0],
                max_vital: 4,
                vital: 20,
                specialty: 20,
                ..Self::BASE
            },
            1 => Self {
                stats: [30, 0, 0, 0, 0, 0],
                vital: 20,
                specialty: 20,
                ..Self::BASE
            },
            2 if recover_on_third => Self {
                vital: 50,
                specialty: 30,
                ..Self::BASE
            },
            2 => Self {
                stats: [8, 8, 8, 8, 8, 10],
                specialty: 30,
                ..Self::BASE
            },
            3 => Self {
                stats: [0, 15, 0, 15, 0, 0],
                vital: 25,
                specialty: 20,
                ..Self::BASE
            },
            4 => Self {
                stats: [0, 0, 30, 0, 0, 0],
                vital: 30,
                specialty: 120,
                ..Self::BASE
            },
            _ => bail!("塔克外出段数越界"),
        })
    }
}

impl IslandGame {
    fn tucker_slot(&self) -> Result<usize> {
        let id = self.base.friend.card_id.context("没有登记塔克")?;
        let slot = self.person_index_of_card(id).context("找不到塔克人头")?;
        let card = self.base.deck.get(slot).context("塔克人头不在卡组中")?;
        ensure!(
            matches!(id, 10128 | 30257) && card.card_id == id && card.data.chara_id == 9049,
            "塔克卡片和人头不符"
        );
        Ok(slot)
    }

    fn scaled_tucker_reward(&self, reward: &Reward) -> ActionValue {
        let effect = 100 + self.base.friend.event_bonus;
        let recovery = 100 + self.base.friend.vital_bonus;
        ActionValue {
            status_pt: reward.stats.map(|value| value * effect / 100),
            vital: reward.vital * recovery / 100,
            max_vital: reward.max_vital,
            motivation: reward.motivation,
            friendship: reward.friendship,
            hint_level: 0,
        }
    }

    fn reward_tucker(&mut self, slot: usize, reward: Reward) -> Result<()> {
        let value = self.scaled_tucker_reward(&reward);
        self.award_stats(value.status_pt)?;
        let uma = &mut self.base.uma;
        uma.max_vital = uma.max_vital.checked_add(value.max_vital).context("塔克体力上限溢出")?;
        uma.vital = uma.vital.saturating_add(value.vital).min(uma.max_vital);
        uma.add_motivation(value.motivation);
        self.base.add_friendship(&mut self.persons, slot, value.friendship);
        self.tucker.next.event = reward.specialty;
        Ok(())
    }

    /// 成功训练时记录实际同训者。训练后事件延至建设与灵感结算之后。
    pub(in crate::game) fn queue_tucker_training(&mut self, partners: impl Iterator<Item = usize>) -> Result<()> {
        if self.base.friend.card_id.is_none() || self.base.friend.out_state == FriendOutState::Away {
            return Ok(());
        }
        let slot = self.tucker_slot()?;
        let mut present = false;
        let mut shared = [0; 6];
        let bonus = Tucker::shared_bonus(&self.base.deck[slot], self.card_unlocked(slot))?;
        let slots = shared.get_mut(..self.base.deck.len()).context("同训卡槽越界")?;
        for i in partners {
            present |= i == slot;
            if self.persons.get(i).context("同训人头越界")?.person_type == PersonType::Card {
                *slots.get_mut(i).context("同训卡槽越界")? = bonus;
            }
        }
        if present {
            ensure!(self.tucker.queued.is_none(), "塔克训练后事件重复登记");
            self.tucker.next.shared = Some(shared);
            self.tucker.queued = Some(slot);
        }
        Ok(())
    }

    /// 首遇必发，之后按事件流判定重复事件，触发后再判定是否提升干劲。
    pub(super) fn finish_tucker_training(&mut self, rng: &mut impl Rng) -> Result<()> {
        let Some(slot) = self.tucker.queued.take() else {
            return Ok(());
        };
        if self.base.friend.out_state == FriendOutState::UnClicked {
            let reward = Reward {
                stats: [5, 5, 5, 0, 0, 0],
                max_vital: 4,
                friendship: 10,
                ..Reward::BASE
            };
            self.reward_tucker(slot, reward)?;
            self.base.friend.out_state = FriendOutState::BeforeUnlock;
        } else {
            let outcome = draw_repeat(self.rules.repeat, self.rules.great, || rng.random_range(0..100u8));
            if outcome == TuckerRepeat::Miss {
                return Ok(());
            }
            let reward = Reward {
                stats: [0, 5, 0, 0, 0, 0],
                motivation: i32::from(outcome == TuckerRepeat::Raised),
                specialty: 20,
                ..Reward::BASE
            };
            self.reward_tucker(slot, reward)?;
        }
        Ok(())
    }

    fn unlock_reward(recover: bool) -> Reward {
        if recover {
            Reward {
                vital: 20,
                stats: [0, 0, 0, 0, 0, 10],
                ..Reward::BASE
            }
        } else {
            Reward {
                stats: [5, 5, 0, 5, 0, 0],
                ..Reward::BASE
            }
        }
    }

    fn unlock_tucker(&mut self, slot: usize, recover: bool) -> Result<()> {
        if !recover {
            self.add_skill_hint(20038, 1, 5)?;
        }
        self.reward_tucker(slot, Self::unlock_reward(recover))?;
        let lucky = &mut self.base.uma.flags.lucky_count;
        *lucky = lucky.checked_add(1).context("幸运体质次数溢出")?;
        self.base.friend.out_state = FriendOutState::AfterUnlock;
        Ok(())
    }

    /// 上回合的临时效果仅用于今天的普通面板。目标赛和合宿直接消耗。
    pub(in crate::game) fn begin_tucker(&mut self, day: u8, _: &mut impl Rng) -> Result<()> {
        if self.base.friend.card_id.is_none() {
            return Ok(());
        }
        let bonus = std::mem::take(&mut self.tucker.next);
        self.tucker.active = if crate::game::schedule::camp(day) || self.target_today(day)? {
            Specialty::default()
        } else {
            bonus
        };
        Ok(())
    }

    pub(super) fn tucker_new_year(&self) -> Option<EventData> {
        (self.base.turn == 24
            && self.base.friend.card_id.is_some()
            && self.base.friend.out_state == FriendOutState::AfterUnlock
            && !self.base.events.contains_key(&NEW_YEAR))
        .then(|| event(NEW_YEAR, "塔克新年"))
    }

    pub(super) fn tucker_unlock(&self, rng: &mut impl Rng) -> Option<EventData> {
        if self.base.friend.out_state != FriendOutState::BeforeUnlock {
            return None;
        }
        let slot = self.person_index_of_card(self.base.friend.card_id?)?;
        let bond = self.persons.get(slot)?.friendship;
        let rate = if bond >= 60 {
            self.rules.unlock_high
        } else {
            self.rules.unlock_low
        };
        (rng.random_range(0..100u8) < rate).then(|| event(UNLOCK, "塔克外出解锁"))
    }

    pub(super) fn apply_tucker_event(&mut self, id: u32) -> Result<()> {
        if self.base.friend.card_id.is_none() {
            return Ok(());
        }
        match id {
            UNLOCK if self.base.friend.out_state == FriendOutState::BeforeUnlock => {
                self.unlock_tucker(self.tucker_slot()?, self.tucker_choices.recover_on_unlock)
            }
            NEW_YEAR
                if self.base.friend.out_state == FriendOutState::AfterUnlock
                    && self.base.turn == 24
                    && self.base.events.get(&NEW_YEAR) == Some(&1) =>
            {
                let reward = Reward {
                    stats: [10, 0, 0, 0, 0, 0],
                    vital: 15,
                    ..Reward::BASE
                };
                self.reward_tucker(self.tucker_slot()?, reward)?;
                self.add_skill_hint(20324, 1, 3)
            }
            _ => Ok(()),
        }
    }

    /// 本回合擅长位权重的万分比。先合并整数分子，落位前只换算一次。
    pub(in crate::game) fn tucker_specialty_bp(&self, slot: usize) -> u32 {
        if self.persons.get(slot).map(|p| p.person_type) != Some(PersonType::Card) {
            return 10_000;
        }
        let bonus = &self.tucker.active;
        let shared = bonus.shared.as_ref().and_then(|slots| slots.get(slot));
        let shared = u32::from(shared.copied().unwrap_or_default());
        let event = u32::from(bonus.event);
        if self.rules.multiply_specialty {
            (100 + shared) * (100 + event)
        } else {
            (100 + shared + event) * 100
        }
    }

    fn next_outing(&self, day: u8, choices: &TuckerChoices) -> Result<(usize, Outing)> {
        let slot = self.tucker_slot()?;
        ensure!(self.base.can_friend_outing(), "塔克外出未解锁或已经用完");
        let mut outing = Tucker::outing(
            day,
            self.card_effects.get(slot).context("塔克等级槽位越界")?.level,
            &self.base.friend.out_used,
            choices,
        )?;
        // 自动外出可以等用掉手里的券再过线。已下发的独立按钮仍按实选结算。
        if let Some(gain) = outing.development
            && self.outing_ticket(gain)? == TicketEffect::Wasted
        {
            outing.development = Some(0);
        }
        Ok((slot, outing))
    }

    fn third_outing(&self, number: u32) -> Result<Outing> {
        ensure!(matches!(number, 1 | 2), "塔克选项编号越界");
        let choices = TuckerChoices {
            recover_on_third: number == 1,
            ..self.tucker_choices
        };
        let (_, outing) = self.next_outing(self.day()?, &choices)?;
        ensure!(outing.step == 2, "塔克第三段外出与当前进度冲突");
        Ok(outing)
    }

    /// 第三段外出本体的卡面倍率后奖励和次日擅长率，不含后续追加事件。
    pub(in crate::game) fn third_outing_preview(&self, number: u32) -> Result<(ActionValue, u8)> {
        let reward = self.third_outing(number)?.reward;
        Ok((self.scaled_tucker_reward(&reward), reward.specialty))
    }

    /// 校验当前解锁条件并取得塔克槽位和卡面倍率后的基础奖励。
    pub(in crate::game) fn unlock_preview(&self, recover: bool) -> Result<(usize, ActionValue)> {
        let slot = self.tucker_slot()?;
        ensure!(
            self.base.friend.out_state == FriendOutState::BeforeUnlock,
            "塔克解锁时点冲突"
        );
        Ok((slot, self.scaled_tucker_reward(&Self::unlock_reward(recover))))
    }

    /// 根据已结算的外出段数和当前回合核实追加事件，返回本次发展 Pt。
    pub(in crate::game) fn outing_bonus(&self, first: bool) -> Result<u16> {
        let slot = self.tucker_slot()?;
        ensure!(
            self.base.friend.out_state == FriendOutState::AfterUnlock && self.base.friend.out_used[0],
            "塔克外出追加事件缺少外出记录"
        );
        let level = self.card_effects.get(slot).context("塔克等级槽位越界")?.level;
        Tucker::outing_extra(self.day()?, level, first).context("塔克追加事件超出建设期")
    }

    // 实局按钮结算当前剧情；第三段在建设期内同时按配置计入后续追加事件。
    pub(in crate::game) fn tucker_choice(&mut self, story: u32, number: u32) -> Result<()> {
        let day = self.day()?;
        let first = number == 1;
        ensure!(matches!(number, 1 | 2), "塔克选项编号越界");
        match story {
            UNLOCK => {
                let (slot, _) = self.unlock_preview(first)?;
                self.unlock_tucker(slot, first)?;
            }
            809049013 => {
                let outing = self.third_outing(number)?;
                self.reward_tucker(self.tucker_slot()?, outing.reward)?;
                self.base.friend.out_used[outing.step] = true;
                if let Some(points) = outing.development {
                    self.credit_outing_extra(day, points)?;
                }
            }
            400011111 => self.credit_outing_extra(day, self.outing_bonus(first)?)?,
            _ => bail!("未知塔克选择剧情 {story}"),
        }
        *self.base.events.entry(story).or_default() += 1;
        Ok(())
    }

    fn credit_outing_extra(&mut self, day: u8, development: u16) -> Result<()> {
        self.progress_mut()?.credit_event(day, development)?;
        self.award_stats([0, 0, 0, 0, 0, 3])
    }

    /// 只读预览合法外出的卡面倍率后奖励和发展 Pt，含追加事件与净增灵感，五维尚未折半。
    pub(crate) fn tucker_outing_preview(&self) -> Result<(ActionValue, u16)> {
        self.ensure_action(&crate::game::Action::TuckerOuting)?;
        let (_, outing) = self.next_outing(self.day()?, &self.tucker_choices)?;
        let mut value = self.scaled_tucker_reward(&outing.reward);
        if let Some((rarity, levels)) = outing.hint() {
            value.hint_level = i32::from(self.hints.gain(20365, rarity, levels));
        }
        if outing.development.is_some() {
            value.status_pt[5] += 3;
        }
        Ok((value, outing.development.unwrap_or_default()))
    }

    /// 消耗一个外出段和一个行动。追加事件有单独的时窗，技能 Pt 固定为 3。
    pub(in crate::game) fn tucker_outing(&mut self) -> Result<()> {
        let day = self.day()?;
        let (slot, outing) = self.next_outing(day, &self.tucker_choices)?;
        // 本体、追加奖励和已使用段数须同时生效，后续一笔领取失败时保留行动机会。
        let mut next = self.clone();
        next.record_action(day, outing.development.unwrap_or_default(), false)?;
        let hint = outing.hint();
        next.reward_tucker(slot, outing.reward)?;
        if let Some((rarity, levels)) = hint {
            next.add_skill_hint(20365, rarity, levels)?;
        }
        if outing.development.is_some() {
            next.award_stats([0, 0, 0, 0, 0, 3])?;
        }
        next.base.friend.out_used[outing.step] = true;
        *self = next;
        Ok(())
    }

    /// 剧本结局之后，仅对已首遇的塔克结算一次。两档均用折半前终值，不再应用卡面倍率。
    pub(super) fn finish_tucker(&mut self) -> Result<()> {
        let state = self.base.friend.out_state;
        if self.base.friend.card_id.is_none()
            || self.tucker.finished
            || !matches!(state, FriendOutState::BeforeUnlock | FriendOutState::AfterUnlock)
        {
            return Ok(());
        }
        let used = &self.base.friend.out_used;
        ensure!(used.len() == 5, "塔克外出进度应有五段");
        // 完成五段的实录是三项折半后各 +9。其余已首遇者暂按笔记的低档模拟。
        let gain = if used.iter().all(|&done| done) {
            [18, 18, 0, 18, 0, 65]
        } else {
            [10, 10, 0, 10, 0, 40]
        };
        self.award_stats(gain)?;
        self.tucker.finished = true;
        Ok(())
    }
}
