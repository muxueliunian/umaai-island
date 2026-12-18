//! 固定事件优先。合宿与禁事件回合仅抑制随机部分。

use anyhow::{Context, Result, ensure};
use rand::Rng;
use rand::seq::IndexedRandom;
use umaai_core::gamedata::{EventData, ExtraStatus};
use umaai_core::{AttributeArray, Data, Ill};
use umasim::game::{Game, PersonType, sample_bucket};

use super::IslandGame;
use crate::game::apply_layer;
use crate::game::schedule::camp;

#[cfg(test)]
mod tests;

impl IslandGame {
    pub(in crate::game) fn begin_events(&self, rng: &mut impl Rng) -> Vec<EventData> {
        let Ok(data) = Data::get() else {
            return Vec::new();
        };
        let mut fixed = self.list_turn_events(&data.events.story_events);
        if let Some(new_year) = self.tucker_new_year() {
            fixed.push(new_year);
        }
        if !fixed.is_empty() || self.day().is_ok_and(camp) || data.consts.no_event_turns.contains(&self.base.turn) {
            return fixed;
        }
        if let Some(unlock) = self.tucker_unlock(rng) {
            return vec![unlock];
        }
        let event = match sample_bucket(&data.consts.get_event_distribution(), rng) {
            Ok(0) => {
                let mut candidates = [0; 6];
                let mut n = 0;
                for (slot, person) in self.persons.iter().take(self.base.deck.len().min(6)).enumerate() {
                    if person.person_type == PersonType::Card && self.person_is_available(slot) {
                        candidates[n] = slot as i32;
                        n += 1;
                    }
                }
                candidates[..n]
                    .choose(rng)
                    .and_then(|&slot| self.base.generate_card_event(slot, rng).ok().flatten())
            }
            Ok(1) => self.base.random_select_event(&data.events.uma_events, rng),
            Ok(2) if self.base.turn >= 12 => data.system_event("drop_motivation").ok().cloned(),
            _ => None,
        };
        event.into_iter().collect()
    }

    pub(in crate::game) fn resolve_event(
        &mut self,
        event: &EventData,
        choice: usize,
        rng: &mut impl Rng,
    ) -> Result<()> {
        ensure!(choice < event.choices.len(), "事件选项越界");
        let before = self.base.uma.five_status;
        let mut result = self.base.apply_base_event(event, choice, rng).context("缺少事件结果")?;
        // 引擎负责结果抽样、卡面倍率与随机项落点。按实际命中项分别换算两笔奖励，不重复抽签。
        let uma = &mut self.base.uma;
        for (i, start) in before.into_iter().enumerate() {
            let gain = result.value.status_pt[i];
            let limit = uma.five_status_limit[i];
            let mut after = apply_layer(start, limit, gain)?;
            if let Some(ExtraStatus::Random { value, .. } | ExtraStatus::LastTrain { value }) = result.extra_status
                && uma.five_status[i] != start.saturating_add(gain).min(limit)
            {
                after = apply_layer(after, limit, value)?;
            }
            uma.five_status[i] = after;
        }
        if let Some(flags) = &mut result.add_flags
            && (flags.bad_trainer || !flags.ill.is_empty())
            && self.base.uma.flags.lucky_count > 0
        {
            self.base.uma.flags.lucky_count -= 1;
            flags.bad_trainer = false;
            flags.ill = Ill::NONE;
        }
        self.base.uma.update_flags(&result);
        if result.value.friendship != 0
            && let Some(slot) = self.base.event_person_target(event, &self.persons)
        {
            ensure!(slot < self.persons.len(), "事件牵绊对象越界");
            self.base
                .add_friendship(&mut self.persons, slot, result.value.friendship);
        }
        if matches!(event.id, 4012 | 4013) {
            let gain = self.base.inherit.inherit(rng);
            let limit = self.base.inherit.inherit_limit(rng);
            self.award_stats(gain)?;
            self.base.uma.five_status_limit.add_eq(&limit);
            self.update_race_filter()?;
        }
        self.apply_tucker_event(event.id)
    }
}
