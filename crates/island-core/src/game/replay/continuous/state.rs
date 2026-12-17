//! 快照只参与比对。只有开局允许初始化继承、生命值、牵绊等资源。

use std::fmt::Debug;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use umaai_core::UmaFlags;
use umasim::game::FriendOutState;

use super::{Aptitudes, IslandGame, Placement};
use crate::game::training::displayed;

pub(super) fn compare<T: PartialEq + Debug>(field: &str, actual: T, recorded: T) -> Result<()> {
    ensure!(actual == recorded, "{field} 不符，计算 {actual:?}，实录 {recorded:?}");
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    stats: [i32; 5],
    limits: [i32; 5],
    pt: i32,
    vital: i32,
    max_vital: i32,
    motivation: i32,
    fans: u32,
    bonds: [i32; 8],
    aptitudes: Aptitudes,
    hints: Vec<(u32, u8, u8)>,
    unique: (u32, u8),
    lucky: i32,
    outing: [usize; 2],
}

impl IslandGame {
    pub(super) fn open_recording(&mut self, record: &Snapshot) -> Result<()> {
        ensure!(
            self.base.deck.len() == 6 && self.persons.len() == 8,
            "开局需要六卡和两位工作人员"
        );
        ensure!(
            record.pt == 0 && record.hints.is_empty() && record.unique.1 == 1,
            "开局必须在登场前且未获得灵感"
        );
        ensure!(
            record.unique.0 > 0 && (1..=5).contains(&record.motivation),
            "开局固有或干劲越界"
        );
        ensure!(
            record.max_vital > 0 && (0..=record.max_vital).contains(&record.vital),
            "开局体力越界"
        );
        for (&value, &limit) in record.stats.iter().zip(&record.limits) {
            ensure!(
                (0..=1200).contains(&value) && (1200..=i32::MAX / 2).contains(&limit),
                "开局五维越界"
            );
        }
        let uma = &mut self.base.uma;
        uma.five_status = record.stats;
        uma.five_status_limit = record.limits.map(|n| n + (n - 1200));
        uma.skill_pt = record.pt;
        uma.total_hints = 0;
        uma.vital = record.vital;
        uma.max_vital = record.max_vital;
        uma.motivation = record.motivation;
        for (slot, &bond) in record.bonds.iter().enumerate() {
            ensure!((0..=100).contains(&bond), "开局牵绊越界");
            self.persons[slot].friendship = bond;
            if let Some(card) = self.base.deck.get_mut(slot) {
                card.friendship = bond;
            }
        }
        self.races.set_aptitudes(record.aptitudes)?;
        self.fans = Some(record.fans);
        self.set_opening_unique(record.unique.0, record.unique.1)?;
        self.verify_snapshot(record)
    }

    pub(super) fn verify_snapshot(&self, record: &Snapshot) -> Result<()> {
        let uma = &self.base.uma;
        compare("五维", uma.five_status.map(displayed), record.stats)?;
        compare("上限", uma.five_status_limit.map(displayed), record.limits)?;
        compare("技能 Pt", uma.skill_pt, record.pt)?;
        compare("体力", uma.vital, record.vital)?;
        compare("体力上限", uma.max_vital, record.max_vital)?;
        compare("干劲", uma.motivation, record.motivation)?;
        compare("粉丝", self.fans, Some(record.fans))?;
        compare("适性", self.observed_aptitudes(), Some(record.aptitudes))?;
        compare("固有", self.observed_unique(), Some(record.unique))?;
        ensure!((0..=1).contains(&record.lucky), "未识别的状态次数");
        let flags = UmaFlags {
            lucky_count: record.lucky,
            ..Default::default()
        };
        compare("完整状态", &uma.flags, &flags)?;
        let friend = &self.base.friend;
        let unlocked = usize::from(friend.out_state == FriendOutState::AfterUnlock);
        let steps = friend.out_used.iter().filter(|&&used| used).count();
        compare("塔克外出", [unlocked, steps], record.outing)?;
        for (slot, &expected) in record.bonds.iter().enumerate() {
            let person = self.persons.get(slot).context("缺少牵绊人头")?;
            compare(&format!("人头 {slot} 牵绊"), person.friendship, expected)?;
            if let Some(card) = self.base.deck.get(slot) {
                compare(&format!("卡槽 {slot} 牵绊"), card.friendship, expected)?;
            }
        }
        let mut observed = self.hints().iter();
        let mut levels = 0;
        for &reward in &record.hints {
            compare("灵感（组、稀有度、等级）", observed.next(), Some(reward))?;
            levels += i32::from(reward.2);
        }
        compare("多余灵感", observed.next(), None)?;
        compare("灵感总等级", uma.total_hints, levels)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Panel {
    pub(super) placement: Placement,
    pub(super) enabled: Vec<u16>,
    state: Snapshot,
    points: u32,
    tickets: Option<u8>,
    facilities: [u16; 6],
    plan: Vec<u16>,
    levels: [usize; 5],
    members: usize,
}

impl IslandGame {
    pub(super) fn verify_panel(&self, record: &Panel) -> Result<()> {
        self.verify_snapshot(&record.state)?;
        let built = self.progress()?.view();
        compare("发展 Pt", built.points, record.points)?;
        compare("设施", built.facilities, record.facilities)?;
        compare("建设顺序", &built.plan, &record.plan)?;
        compare("人员数", self.persons.len(), record.members)?;
        compare(
            "普通训练等级",
            std::array::from_fn(|i| self.ordinary_level(i)),
            record.levels,
        )?;
        if crate::game::schedule::camp(self.day()?) {
            ensure!(record.tickets.is_none(), "合宿及 URA 未显示券库存");
        } else {
            compare("岛训券", Some(built.tickets), record.tickets)?;
        }
        Ok(())
    }
}
