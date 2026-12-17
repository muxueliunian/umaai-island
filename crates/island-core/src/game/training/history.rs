//! 只保存固有实际需要的跨回合信息。编组奖励仅在新建离线局时发放。

use anyhow::{Context, Result, ensure};

use super::{Action, IslandGame, Participants};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::game) struct SupportHistory {
    pub(super) friend_counts: [u8; 6],
    pub(super) observed_failure: [Option<u8>; 5],
}

impl SupportHistory {
    pub(in crate::game) fn next_turn(&mut self) {
        self.observed_failure.fill(None);
    }
}

impl IslandGame {
    pub(in crate::game) fn grant_starting_bonds(&mut self) -> Result<()> {
        let mut total = 0;
        for card in &self.base.deck {
            if card.data.unique_effect_type == 15 && self.card_unlocked(card) {
                let [115, 14, amount, 0, 0, 0] = *card.data.unique_effect_param.as_slice() else {
                    anyhow::bail!("卡 {} 的编组牵绊参数异常", card.card_id);
                };
                ensure!((0..=100).contains(&amount), "初始牵绊加成越界");
                total += amount;
            }
        }
        if total > 0 {
            for slot in 0..self.base.deck.len() {
                self.base.add_friendship(&mut self.persons, slot, total);
            }
        }
        Ok(())
    }

    fn has_failure_card(&self, participants: &Participants) -> bool {
        participants.supports().any(|(slot, _)| {
            self.base
                .deck
                .get(slot)
                .is_some_and(|card| card.data.unique_effect_type == 12 && self.card_unlocked(card))
        })
    }

    /// 登记中山庆典参训时的实测面板失败率。训练格从 0 计，输入按 0–100 的整数百分比。
    ///
    /// 只接受当前未行动的对应训练格，须为原值或零。换回合清除。同一面板的重复输入必须一致。
    pub fn set_observed_failure_rate(&mut self, day: u8, train: u8, rate: u8) -> Result<()> {
        self.require_observed()?;
        ensure!(day == self.day()? && rate <= 100, "实测失败率或回合越界");
        let action = Action::Train(train);
        self.ensure_action(&action)?;
        ensure!(
            self.has_failure_card(&self.participants(&action)?),
            "该格没有参训的中山庆典"
        );
        let mut checked = self.clone();
        let observed = checked
            .support_history
            .observed_failure
            .get_mut(usize::from(train))
            .context("训练格越界")?;
        ensure!(observed.is_none_or(|previous| previous == rate), "同一格失败率输入冲突");
        *observed = Some(rate);
        checked.calculate(&action)?;
        self.support_history = checked.support_history;
        Ok(())
    }

    pub(super) fn known_failure_rate(&self, people: &Participants, index: usize, rate: u8) -> Result<u8> {
        if !self.has_failure_card(people) {
            return Ok(rate);
        }
        match self.support_history.observed_failure.get(index).context("训练格越界")? {
            Some(observed) => {
                ensure!(
                    *observed == 0 || *observed == rate,
                    "卡 30108 的失败率必须为 0 或该格原值 {rate}"
                );
                Ok(*observed)
            }
            None if rate == 0 => Ok(0),
            None => anyhow::bail!("卡 30108 缺少本格实测失败率，请用 set_observed_failure_rate 登记"),
        }
    }

    /// 只在实际参训的对应卡自身触发友情时记一次，行动前的增益沿用旧层数。
    pub(super) fn after_friend_training(&self, people: &Participants, island: bool, success: bool) -> Result<[u8; 6]> {
        let mut counts = self.support_history.friend_counts;
        for (slot, _) in people.supports() {
            let card = self.base.deck.get(slot).context("友情训练卡槽越界")?;
            if card.data.unique_effect_type != 6 || !self.card_unlocked(card) {
                continue;
            }
            let count = counts.get_mut(slot).context("友情训练层数卡槽越界")?;
            if *count == 5 || people.shining_count() == 0 {
                continue;
            }
            ensure!(success, "卡 {} 的失败训练友情计次尚未核实", card.card_id);
            ensure!(!island, "卡 {} 的岛训友情计次尚未核实", card.card_id);
            ensure!(
                people.is_shining(slot),
                "卡 {} 仅同训其他卡友情的计次尚未核实",
                card.card_id
            );
            *count += 1;
        }
        Ok(counts)
    }
}
