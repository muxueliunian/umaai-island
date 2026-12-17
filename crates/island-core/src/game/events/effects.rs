//! 单笔已知事件的结算。调用方在局面副本上依次应用各笔事件。

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Deserializer, Serialize};
use umaai_core::{Ill, UmaFlags};
use umasim::game::{BasePerson, PersonType, SupportCard, Uma};

use super::HintLedger;
use crate::game::Stage;
use crate::game::rewards;

// 单次结算只借用会变化的资源。事件历史不持有整局，也不接触随机流和行动列表。
pub(super) struct EventTarget<'a> {
    pub(super) uma: &'a mut Uma,
    pub(super) persons: &'a mut [BasePerson],
    pub(super) deck: &'a mut [SupportCard],
    pub(super) hints: &'a mut HintLedger,
    pub(super) stage: Stage,
    pub(super) raced: bool,
    pub(super) generated: bool,
    pub(super) trained: bool,
}

/// 一笔通用事件的已知效果。五维按单层奖励结算，牵绊和干劲使用实际变化量。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventEffects {
    /// 速、耐、力、根、智、技能 Pt。五维正数为折半前增量，负数直接扣引擎原值。
    pub stats: [i32; 6],
    /// 五维上限的引擎原值变化量，在同笔属性奖励前生效。
    pub limits: [i32; 5],
    /// 体力变化量，结算后限制在零和新的最大体力之间。
    pub vital: i32,
    /// 最大体力变化量，在同笔体力变化前生效。
    pub max_vital: i32,
    /// 已结算心情盾后的干劲净变化量，盾的剩余次数由 `flags` 指定。
    pub motivation: i32,
    /// 零基人头槽位与牵绊净变化量。支援、理事长、记者各自至多一条，已包含爱娇效果。
    pub bonds: Vec<(usize, i32)>,
    /// 技能组、稀有度和灵感等级增量。同一技能组与稀有度的组合至多一条。
    pub hints: Vec<(u32, u8, u8)>,
    /// 完整的事件后状态。省略或为 `None` 时保留原状态，提供时所有字段均须明确。
    #[serde(default, deserialize_with = "read_flags")]
    pub flags: Option<UmaFlags>,
}

// 引擎支持稀疏的状态增减表。这里读的是完整结果，不能把漏填的状态当作已解除。
fn read_flags<'de, D: Deserializer<'de>>(input: D) -> Result<Option<UmaFlags>, D::Error> {
    #[derive(Deserialize)]
    #[serde(remote = "UmaFlags", deny_unknown_fields)]
    struct CompleteFlags {
        qiezhe: bool,
        xiaoqie: bool,
        aijiao: bool,
        good_trainer: bool,
        bad_trainer: bool,
        positive_thinking_count: i32,
        refresh_mind: i32,
        lucky_count: i32,
        doll: bool,
        ill: Ill,
    }

    #[derive(Deserialize)]
    struct Snapshot(#[serde(deserialize_with = "CompleteFlags::deserialize")] UmaFlags);

    Ok(Option::<Snapshot>::deserialize(input)?.map(|snapshot| snapshot.0))
}

impl EventEffects {
    /// 在调用方的事件事务中结算一次。输入与当前局面不符或算术溢出时返回错误。
    pub(super) fn apply(&self, game: &mut EventTarget<'_>) -> Result<()> {
        self.apply_uma(game.uma)?;
        self.apply_bonds(game)?;
        self.validate_hints()?;
        for &(group, rarity, levels) in &self.hints {
            game.hints.add(&mut game.uma.total_hints, group, rarity, levels)?;
        }
        Ok(())
    }

    pub(super) fn validate_hints(&self) -> Result<()> {
        let mut skills = BTreeSet::new();
        for &(group, rarity, levels) in &self.hints {
            ensure!(
                skills.insert((group, rarity)),
                "事件灵感组 {group} 稀有度 {rarity} 重复"
            );
            ensure!((1..=5).contains(&levels), "事件灵感等级增量越界");
            ensure!(group > 0 && rarity > 0, "技能组或稀有度无效");
        }
        Ok(())
    }

    fn apply_uma(&self, uma: &mut Uma) -> Result<()> {
        for (i, value) in uma.five_status.iter_mut().enumerate() {
            let limit = &mut uma.five_status_limit[i];
            ensure!((0..=*limit).contains(value), "事件前属性 {i} 越界");
            *limit = limit.checked_add(self.limits[i]).context("事件属性上限溢出")?;
            ensure!(*limit > 0, "事件属性上限必须为正");
            let delta = self.stats[i];
            let raw = value.checked_add(delta).context("事件属性溢出")?;
            *value = if delta > 0 {
                rewards::apply_layer(*value, *limit, delta)?
            } else {
                ensure!((0..=*limit).contains(&raw), "事件后属性 {i} 越界");
                raw
            };
        }
        uma.skill_pt = uma.skill_pt.checked_add(self.stats[5]).context("事件技能 Pt 溢出")?;
        ensure!(uma.skill_pt >= 0, "事件后技能 Pt 不能为负");
        ensure!((0..=uma.max_vital).contains(&uma.vital), "事件前体力越界");
        uma.max_vital = uma.max_vital.checked_add(self.max_vital).context("事件最大体力溢出")?;
        ensure!(uma.max_vital > 0, "最大体力必须为正");
        uma.vital = uma
            .vital
            .checked_add(self.vital)
            .context("事件体力溢出")?
            .clamp(0, uma.max_vital);
        ensure!((1..=5).contains(&uma.motivation), "事件前干劲越界");
        uma.motivation = uma.motivation.checked_add(self.motivation).context("事件干劲溢出")?;
        ensure!((1..=5).contains(&uma.motivation), "事件后干劲越界");
        if let Some(flags) = &self.flags {
            ensure!(
                flags.positive_thinking_count >= 0 && flags.refresh_mind >= 0 && flags.lucky_count >= 0,
                "事件状态计数不能为负"
            );
            ensure!(!(flags.qiezhe && flags.xiaoqie), "切者和小切不能并存");
            ensure!(!flags.ill.contains(Ill::ANY), "病症通配符不能作为事件后状态");
            ensure!(
                flags.bad_trainer == flags.ill.contains(Ill::BAD_TRAINER),
                "不擅长训练与病症标志不一致"
            );
            uma.flags.clone_from(flags);
        }
        Ok(())
    }

    fn apply_bonds(&self, game: &mut EventTarget<'_>) -> Result<()> {
        let mut slots = BTreeSet::new();
        for &(slot, delta) in &self.bonds {
            ensure!(slots.insert(slot), "事件牵绊槽位 {slot} 重复");
            let person = game.persons.get_mut(slot).context("事件牵绊槽位越界")?;
            ensure!(person.person_index == i32::try_from(slot)?, "事件牵绊人头槽位不符");
            ensure!((0..=100).contains(&person.friendship), "事件前牵绊越界");
            let after = person.friendship.checked_add(delta).context("事件牵绊溢出")?;
            ensure!((0..=100).contains(&after), "事件后牵绊越界");
            if let Some(card) = game.deck.get_mut(slot) {
                let support = matches!(
                    person.person_type,
                    PersonType::Card | PersonType::ScenarioCard | PersonType::OtherFriend | PersonType::TeamCard
                );
                ensure!(
                    support && person.card_id == Some(card.card_id) && person.friendship == card.friendship,
                    "事件牵绊槽位 {slot} 的人头与支援卡不一致"
                );
                card.friendship = after;
            } else {
                ensure!(
                    person.card_id.is_none() && matches!(person.person_type, PersonType::Yayoi | PersonType::Reporter),
                    "事件牵绊只接受支援卡、理事长和记者"
                );
            }
            person.friendship = after;
        }
        Ok(())
    }
}
