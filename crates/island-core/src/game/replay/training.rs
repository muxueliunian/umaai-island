//! 台服 12 月 17 日实录。面板输入、训练预览与行动响应分开存放，不用预览驱动结算。

use anyhow::{Context, Result};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Deserialize;
use umasim::game::Game;
use umasim::search::FlatSearchGame;
use umasim::trainer::RandomTrainer;

use super::{GAINS, SPENT, game_for_replay, plan};
use crate::game::{Action, BuildPlan, IslandGame, Stage};
use crate::testing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Panel {
    day: u8,
    levels: [usize; 5],
    input: Input,
    previews: Vec<Preview>,
    result: Option<Receipt>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    status: [i32; 5],
    limits: [i32; 5],
    vital: i32,
    max_vital: i32,
    motivation: i32,
    // 本局按六个卡槽、理事长、记者、额外 PJ 加入顺序编号。只有前八人有牵绊。
    bonds: [i32; 8],
    outside: [Vec<i32>; 5],
    house: Vec<usize>,
    marked: Vec<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    id: u16,
    lower: [i32; 6],
    upper: [i32; 6],
    vital: i32,
    failure: u8,
    development: Option<u16>,
    hints: Vec<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    id: u16,
    gains: [i32; 6],
    vital: i32,
    development: u32,
    bonds: [i32; 8],
}

impl Input {
    fn restore(&self, game: &mut IslandGame) {
        // 面板只给出显示值，超过 1200 的部分还原为对应的偶数原值。
        let raw = |v: i32| v + (v - 1200).max(0);
        let uma = game.uma_mut();
        uma.five_status = self.status.map(raw);
        uma.five_status_limit = self.limits.map(raw);
        uma.vital = self.vital;
        uma.max_vital = self.max_vital;
        uma.motivation = self.motivation;
        game.base.distribution = self.outside.to_vec();
        game.house.clone_from(&self.house);
        for (slot, &bond) in self.bonds.iter().enumerate() {
            game.persons[slot].friendship = bond;
            game.persons[slot].is_hint = self.marked.contains(&slot);
            if let Some(card) = game.base.deck.get_mut(slot) {
                card.friendship = bond;
            }
        }
    }
}

impl Preview {
    fn check(&self, game: &IslandGame, action: &Action) -> Result<()> {
        let t = game.day()?;
        let id = self.id;
        let mut actual = game.training_preview(action).with_context(|| format!("T{t} {id}"))?;
        assert_eq!(actual.lower, self.lower, "T{t} {id} 下层");
        assert_eq!(actual.upper, self.upper, "T{t} {id} 上层");
        assert_eq!(actual.vitality, self.vital, "T{t} {id} 体力");
        assert_eq!(actual.failure_rate, self.failure, "T{t} {id} 失败率");
        // T1–2 及 T61 起没有发展 Pt 预览行。实选时另核对行动响应的直接差值。
        let has_points = (3..=60).contains(&t);
        assert_eq!(self.development.is_some(), has_points, "T{t} {id} 发展 Pt 预览行");
        assert_eq!(actual.development, self.development.unwrap_or(0), "T{t} {id} 发展 Pt");
        actual.hint_candidates.sort_unstable();
        assert_eq!(actual.hint_candidates, self.hints, "T{t} {id} 灵感标记");
        Ok(())
    }
}

impl Receipt {
    fn check(&self, game: &mut IslandGame, action: &Action, rng: &StdRng) -> Result<()> {
        let t = game.day()?;
        let id = self.id;
        let mut tested = game.clone();
        tested
            .settle_training(action, true, &mut rng.clone())
            .with_context(|| format!("T{t} {id} 训练成功结算"))?;
        let display = |x: i32| x.min(1200) + (x - 1200).max(0) / 2;
        let before = game.uma();
        let after = tested.uma();
        let mut gains = [0; 6];
        for (i, value) in gains[..5].iter_mut().enumerate() {
            *value = display(after.five_status[i]) - display(before.five_status[i]);
        }
        gains[5] = after.skill_pt - before.skill_pt;
        assert_eq!(gains, self.gains, "T{t} {id} 实得五维与技能 Pt");
        assert_eq!(after.vital - before.vital, self.vital, "T{t} {id} 实得体力");
        let points = game.progress()?.view().points + self.development;
        assert_eq!(tested.progress()?.view().points, points, "T{t} {id} 行动后发展 Pt");

        // 仅核对行动本体。后续建设、灵感和塔克事件均未结算。
        for (i, &delta) in self.bonds.iter().enumerate() {
            let bond = game.persons[i].friendship + delta;
            assert_eq!(tested.persons[i].friendship, bond, "T{t} {id} 人头 {i} 牵绊");
            if let Some(card) = tested.base.deck.get(i) {
                assert_eq!(card.friendship, bond, "T{t} {id} 卡槽 {i} 牵绊");
            }
        }

        if t == 15 {
            assert_eq!(tested.persons[3].friendship, 60);
            assert_eq!(tested.progress()?.view().tickets, 0);
            assert!(tested.next());
            assert_eq!(tested.stage, Stage::End);
            tested.run_fixture_stage(&RandomTrainer, &mut rng.clone())?;
            assert_eq!(tested.persons[3].friendship, 65);
            assert_eq!(tested.base.deck[3].friendship, 65);
            assert_eq!(tested.progress()?.view().tickets, 1);
            let paid = tested.clone();
            tested.run_stage(&RandomTrainer, &mut rng.clone())?;
            assert_eq!(tested, paid, "重复进入结算不能多发一次灵感");
        }

        // 主线只用已经执行的普通训练累计成功次数，合宿不计入升级。
        if let Action::Train(slot) = action
            && matches!(id, 101 | 105 | 102 | 103 | 106)
        {
            game.base.train_level_count[usize::from(*slot)] += 1;
        }
        let counts = tested.base.train_level_count;
        assert_eq!(counts, game.base.train_level_count, "T{t} {id} 成功次数");
        Ok(())
    }
}

impl Panel {
    fn check(&self, game: &mut IslandGame, rng: &StdRng) -> Result<()> {
        let t = self.day;
        self.input.restore(game);
        let levels: [usize; 5] = std::array::from_fn(|i| game.ordinary_level(i));
        assert_eq!(levels, self.levels, "T{t} 普通训练等级");
        let mut actions = Vec::new();
        for action in game.list_actions()? {
            if matches!(action, Action::Train(_) | Action::IslandTrain) {
                let id = action.command_id(t)?.context("训练缺少指令编号")?;
                actions.push((id, action));
            }
        }
        assert_eq!(actions.len(), self.previews.len(), "T{t} 可选训练数");
        let find = |id: u16| {
            actions
                .iter()
                .find(|a| a.0 == id)
                .map(|a| &a.1)
                .with_context(|| format!("T{t} 缺少训练 {id}"))
        };
        for row in &self.previews {
            row.check(game, find(row.id)?)?;
        }
        if let Some(receipt) = &self.result {
            receipt.check(game, find(receipt.id)?, rng)?;
        }
        Ok(())
    }
}

#[test]
fn replay_training_previews_and_direct_successes() -> Result<()> {
    let path = testing::repo_root().join("tests/fixtures/training/dec17.json");
    let panels: Vec<Panel> = serde_json::from_slice(&std::fs::read(path)?)?;
    assert_eq!(panels.len(), 65);
    assert_eq!(panels.iter().map(|p| p.previews.len()).sum::<usize>(), 363);
    assert_eq!(panels.iter().filter(|p| p.result.is_some()).count(), 58);
    let mut panels = panels.into_iter().peekable();
    let mut game = game_for_replay()?;
    game.use_taiwan_training()?;
    let mut rng = StdRng::seed_from_u64(7);
    loop {
        let t = game.day()?;
        match game.stage {
            Stage::Plan => {
                let targets = plan(if t == 3 { t } else { t + 1 });
                game.apply_root_action(&Action::Plan(BuildPlan::ordered(targets)?), &mut rng)?;
            }
            Stage::Train => {
                if let Some(panel) = panels.next_if(|p| p.day == t) {
                    panel.check(&mut game, &rng)?;
                }
                let i = usize::from(t - 1);
                let gain = if t <= 60 { GAINS[i / 12][i % 12] } else { 0 };
                game.record_turn(t, gain, SPENT.contains(&t))?;
            }
            _ => game.run_fixture_stage(&RandomTrainer, &mut rng)?,
        }
        if !game.next() {
            break;
        }
    }
    assert!(panels.next().is_none());
    assert_eq!(game.base.train_level_count, [5, 7, 8, 8, 8]);
    Ok(())
}
