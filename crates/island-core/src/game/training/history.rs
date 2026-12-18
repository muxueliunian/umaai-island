//! 只保存固有实际需要的跨回合信息。编组奖励仅在新建离线局时发放。

use anyhow::{Context, Result, ensure};
use umasim::game::SupportCard;

use super::{IslandGame, Participants};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::game) struct SupportHistory {
    pub(super) friend_counts: [u8; 6],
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

    pub(super) fn tracks_friend_training(&self, card: &SupportCard) -> bool {
        card.data.unique_effect_type == 6 && self.card_unlocked(card)
    }

    /// 只在实际参训的对应卡自身触发友情时记一次，行动前的增益沿用旧层数。
    pub(super) fn after_friend_training(&self, people: &Participants, island: bool, success: bool) -> Result<[u8; 6]> {
        let mut counts = self.support_history.friend_counts;
        if island || !success {
            return Ok(counts);
        }
        for (slot, _) in people.supports() {
            let card = self.base.deck.get(slot).context("友情训练卡槽越界")?;
            if !self.tracks_friend_training(card) {
                continue;
            }
            let count = counts.get_mut(slot).context("友情训练层数卡槽越界")?;
            if *count >= 5 || !people.is_shining(slot) {
                continue;
            }
            *count += 1;
        }
        Ok(counts)
    }
}
