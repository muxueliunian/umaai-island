//! 按服别和对局复播实际观测。解锁机会按首遇次日至首次解锁计，不推断服务端抽签频率。

use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Deserialize;

use super::*;
use crate::game::Stage;
use crate::game::replay::game_for_replay;
use crate::game::schedule::{camp, island_day};
use crate::testing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    region: String,
    date: String,
    card: u32,
    slot: usize,
    meet: u8,
    unlock: Vec<Unlock>,
    repeat: Vec<Training>,
}

// 游戏回合、事件前牵绊、解锁标记。
#[derive(Deserialize)]
struct Unlock(u8, i32, u8);

// 游戏回合、实际指令、事件前后干劲、重复事件标记。未触发的合格同训也保留。
#[derive(Deserialize)]
struct Training(u8, u16, i32, i32, u8);

impl Sample {
    fn check_unlocks(&self, initial: &IslandGame, unlocked: u8) -> Result<[(u8, u8); 2]> {
        let mut counts = [(0, 0); 2];
        assert_eq!(self.unlock.len(), usize::from(unlocked - self.meet));
        for (day, &Unlock(t, bond, hit)) in (self.meet + 1..=unlocked).zip(&self.unlock) {
            assert_eq!((t, hit), (day, u8::from(day == unlocked)));
            let mut game = initial.clone();
            game.base.turn = i32::from(day) - 1;
            game.stage = Stage::Begin;
            game.base.friend.out_state = FriendOutState::BeforeUnlock;
            game.persons[5].friendship = bond;
            game.base.deck[5].friendship = bond;
            game.set_observed_tucker_unlock(day, hit == 1)?;
            let mut rng = StdRng::seed_from_u64(1);
            let before = rng.clone();
            game.begin_tucker(day, &mut rng)?;
            assert_eq!(rng, before, "T{day} 解锁消耗了事件流");
            let check = game.tucker_report().unlock.context("缺少解锁记录")?;
            assert_eq!((check.day, check.bond), (day, bond), "T{day} 解锁前");
            assert_eq!((check.observed, check.outcome), (true, hit == 1), "T{day} 解锁");
            let state = if hit == 1 {
                FriendOutState::AfterUnlock
            } else {
                FriendOutState::BeforeUnlock
            };
            assert_eq!(game.base.friend.out_state, state, "T{day} 外出状态");
            let count = &mut counts[usize::from(check.bond >= 60)];
            count.0 += u8::from(check.outcome);
            count.1 += 1;
        }
        Ok(counts)
    }

    fn check_training(&self, initial: &IslandGame, unlocked: u8) -> Result<[(u8, u8); 3]> {
        let mut counts = [(0, 0); 3];
        let mut previous = self.meet;
        let mut visible = Vec::new();
        for &Training(day, command, before, after, hit) in &self.repeat {
            assert!(day > previous, "T{day} 重复或早于首遇");
            previous = day;
            let group = match command {
                101..=103 | 105..=106 if !camp(day) => 0,
                3101 if island_day(day) => 1,
                3601..=3605 if camp(day) => 2,
                _ => bail!("T{day} 不支持的训练指令 {command}"),
            };
            let observed = match (hit, before, after) {
                (0, 1..=5, _) if before == after => TuckerRepeat::Miss,
                (1, 5, 5) => TuckerRepeat::Capped,
                (1, 1..=4, _) if before == after => TuckerRepeat::Steady,
                (1, 1..=4, _) if after == before + 1 => TuckerRepeat::Raised,
                _ => bail!("T{day} 重复事件标记 {hit} 与干劲 {before}→{after} 不符"),
            };
            let mut game = initial.clone();
            game.base.turn = i32::from(day) - 1;
            game.stage = Stage::End;
            game.base.friend.out_state = if day < unlocked {
                FriendOutState::BeforeUnlock
            } else {
                FriendOutState::AfterUnlock
            };
            game.base.uma.motivation = before;
            game.queue_tucker_training([5].into_iter())?;
            game.set_observed_tucker_repeat(day, observed)?;
            let mut rng = StdRng::seed_from_u64(1);
            let untouched = rng.clone();
            game.finish_tucker_training(&mut rng)?;
            assert_eq!(rng, untouched, "T{day} 重复事件消耗了事件流");
            let check = game.tucker_report().repeat.context("缺少重复事件记录")?;
            assert_eq!((check.day, check.motivation), (day, before), "T{day} 训练后事件前");
            assert_eq!((check.observed, check.outcome), (true, observed), "T{day} 同训");
            assert_eq!(game.base.uma.motivation, after, "T{day} 干劲");
            assert_eq!(game.tucker.next.event, 20 * hit, "T{day} 次回合擅长率");
            if matches!(check.outcome, TuckerRepeat::Steady | TuckerRepeat::Raised) {
                visible.push((day, before, after));
            }
            counts[group].0 += u8::from(check.outcome != TuckerRepeat::Miss);
            counts[group].1 += 1;
        }
        // 22 次触发中只有台服短局 T16 干劲未满，其余 21 次均无法判定有无额外升档。
        if self.region == "TW" && self.date == "2026-11-16" {
            assert_eq!(visible, [(16, 4, 4)]);
        } else {
            assert!(visible.is_empty());
        }
        Ok(counts)
    }
}

#[test]
fn replay_observed_tucker_events_by_region_and_session() -> Result<()> {
    let path = testing::repo_root().join("tests/fixtures/tucker.json");
    let samples: [Sample; 3] = serde_json::from_slice(&std::fs::read(path)?)?;
    let initial = game_for_replay()?;
    let slot = initial.tucker_slot()?;
    let card = &initial.base.deck[slot];
    assert_eq!((slot, card.card_id, card.rank), (5, 30257, 4));
    // 各组均为（命中数，机会数）。解锁按牵绊 <60、≥60，同训按普通、岛训、合宿及 URA。
    for (region, date, meet, unlocked, unlocks, repeats) in [
        ("JP", "2026-11-16", 4, 11, [(0, 6), (1, 1)], [(3, 4), (2, 4), (0, 0)]),
        ("TW", "2026-11-16", 3, 9, [(0, 5), (1, 1)], [(3, 5), (1, 3), (0, 0)]),
        ("TW", "2026-12-17", 7, 20, [(0, 11), (1, 2)], [(4, 10), (7, 11), (2, 2)]),
    ] {
        let sample = samples
            .iter()
            .find(|s| s.region == region && s.date == date)
            .with_context(|| format!("缺少 {region} {date} 塔克实录"))?;
        assert_eq!((sample.slot, sample.card, sample.meet), (6, 302574, meet));
        let mut game = initial.clone();
        if region == "TW" {
            game.use_taiwan_training()?;
        }
        // 故意让模拟参数与实录冲突，观测仍应决定结算。
        game.rules.unlock_low = 100;
        game.rules.unlock_high = 0;
        game.rules.repeat = 0;
        game.rules.great = 100;
        assert_eq!(sample.check_unlocks(&game, unlocked)?, unlocks, "{region} {date}");
        assert_eq!(sample.check_training(&game, unlocked)?, repeats, "{region} {date}");
    }
    Ok(())
}
