//! 台服 12 月 17 日完整赛程和日服 11 月 16 日 T20。各场从实录面板恢复，建设按期连续推进。

use anyhow::{Context, Result};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Deserialize;
use umasim::game::Game;
use umasim::search::FlatSearchGame;

use super::super::tests::known_turn;
use crate::game::replay::game_for_replay;
use crate::game::{
    Action, ActionOutcome, BuildPlan, EventEffects, EventSource, IslandGame, KnownEvent, KnownEvents, RaceGoal,
    RaceResult, Stage,
};
use crate::testing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipts {
    taiwan: [Receipt; 13],
    japan: Receipt,
}

fn receipts() -> Result<Receipts> {
    let path = testing::repo_root().join("tests/fixtures/race_results.json");
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    day: u8,
    program_id: u32,
    rank: u16,
    fans_before: u32,
    gained_fans: u32,
    race_fans: u32,
    story_fans: u32,
    fans_after: u32,
    // race_out 和下一次 check_event 的显示值。gain 是已含赛后加成、尚未折半的单笔输入。
    before: [i32; 6],
    gain: [i32; 6],
    after: [i32; 6],
    limits: [i32; 5],
    max_vital: i32,
    vital: [i32; 2],
    chair: [i32; 2],
    reporter: [i32; 2],
    // 400011105 单独发放。T61 起无此事件。
    development: u16,
    points: [u32; 2],
}

fn raw(displayed: i32) -> i32 {
    displayed + (displayed - 1200).max(0)
}

fn five([speed, stamina, power, guts, wiz, _]: [i32; 6]) -> [i32; 5] {
    [speed, stamina, power, guts, wiz].map(raw)
}

fn story(story: u32, stats: [i32; 6]) -> KnownEvent {
    KnownEvent {
        story,
        source: EventSource::Uma,
        choice: None,
        max_times: None,
        exclusive_group: None,
        effects: EventEffects { stats, ..Default::default() },
    }
}

impl Receipt {
    fn restore(&self, game: &mut IslandGame) -> Result<()> {
        let t = self.day;
        assert_eq!((game.day()?, game.stage), (t, Stage::Train));
        assert_eq!(game.progress()?.view().points, self.points[0], "T{t} 行动前发展 Pt");
        assert_eq!(self.fans_before + self.gained_fans, self.race_fans, "T{t} 比赛粉丝");
        assert_eq!(self.race_fans + self.story_fans, self.fans_after, "T{t} 剧情粉丝");
        game.set_fan_count(t, self.fans_before)?;
        let uma = game.uma_mut();
        uma.five_status = five(self.before);
        uma.five_status_limit = self.limits.map(raw);
        uma.skill_pt = self.before[5];
        uma.vital = self.vital[0];
        uma.max_vital = self.max_vital;
        uma.motivation = 5;
        if t == 20 {
            // 日服报名时速度 505。赛前 501090600 结算后才是 race_out 的 510。
            assert_eq!(self.before[0], 510);
            uma.five_status[0] = 505;
        }
        game.persons[6].friendship = self.chair[0];
        game.persons[7].friendship = self.reporter[0];
        if t == 34 {
            // 只还原本次升档的技能，隔离此前建设节点随机抽到的灵感。
            game.hints = Default::default();
            game.uma_mut().total_hints = 0;
            game.add_skill_hint(20111, 1, 3)?;
        }
        Ok(())
    }

    fn check_reward(&self, game: &IslandGame) {
        let t = self.day;
        let uma = game.uma();
        assert_eq!(uma.five_status, five(self.after), "T{t} 赛后五维原值");
        assert_eq!(uma.five_status_limit, self.limits.map(raw), "T{t} 五维上限");
        assert_eq!(uma.skill_pt, self.after[5], "T{t} 赛后技能 Pt");
        assert_eq!((uma.vital, uma.max_vital), (self.vital[1], self.max_vital), "T{t} 体力");
        assert_eq!(game.persons[6].friendship, self.chair[1], "T{t} 理事长");
        assert_eq!(game.persons[7].friendship, self.reporter[1], "T{t} 记者");
        assert_eq!(game.view().fans, Some(self.fans_after), "T{t} 粉丝");
        if t == 34 {
            assert_eq!(game.hints().level(20111, 1), 4);
        }
    }

    fn replay(&self, game: &mut IslandGame, action: Action, rng: &mut StdRng) -> Result<i32> {
        let t = self.day;
        self.restore(game)?;
        assert_eq!(
            game.race_development_preview(&action)?,
            self.development,
            "T{t} 发展 Pt 预览"
        );
        let (goal, vital, bonds) = match action {
            Action::TargetRace => (RaceGoal::Met, 0, vec![(6, 4)]),
            Action::FinalRace => (RaceGoal::Met, 0, vec![]),
            Action::Race => (RaceGoal::NotRequired, -15, vec![(7, 15)]),
            _ => unreachable!("赛程夹具只接受比赛"),
        };
        let effects = EventEffects {
            stats: self.gain,
            vital,
            bonds,
            hints: if t == 34 { vec![(20111, 1, 1)] } else { vec![] },
            ..Default::default()
        };
        let outcome = ActionOutcome::Race {
            result: RaceResult {
                program_id: self.program_id,
                rank: self.rank,
                fans: self.fans_after,
                effects,
                development: self.development,
                goal,
            },
        };
        let events = match t {
            20 => vec![story(501090600, [5, 0, 0, 0, 0, 0])],
            44 => vec![story(501029116, [0, 0, 0, 10, 0, 0])],
            _ => vec![],
        };
        let before = game.uma().skill_pt;
        game.apply_root_action(&action, rng)?;
        assert_eq!(game.view().fans, None, "T{t} 赛后粉丝尚未确认");
        assert_eq!(game.uma().skill_pt, before, "T{t} 报名时提前发奖");
        assert_eq!(game.progress()?.view().points, self.points[0]);
        assert!(game.next());
        assert_eq!(game.stage, Stage::End);

        // T44 后接角色事件和建设，T78 后接结局。在副本上截取首笔，主线仍执行完整 End。
        let first = if matches!(t, 44 | 78) {
            let mut first = game.clone();
            let pending = first.event_progress.action.context("缺少赛后事件")?;
            first.after_action(pending, Some(outcome.clone()))?;
            self.check_reward(&first);
            assert_eq!(first.progress()?.view().points, self.points[0]);
            Some(first.uma().skill_pt)
        } else {
            None
        };
        let mut without_story = (t == 44).then(|| game.clone());
        game.settle_events(
            t,
            KnownEvents::End {
                outcome: Some(outcome.clone()),
                events,
            },
        )?;
        if first.is_none() {
            self.check_reward(game);
        }
        let record = game.last_race().context("缺少已结算的比赛")?;
        let grade = match t {
            12 => 900,
            20 | 38 => 300,
            _ => 100,
        };
        assert_eq!((record.day, record.program_id), (t, self.program_id));
        assert_eq!((record.grade, record.rank, record.goal), (grade, 1, goal), "T{t}");
        assert_eq!(record.fans, self.fans_after);
        assert_eq!(game.view().fans, Some(self.fans_after));
        assert_eq!(record.development, self.development);
        let progress = game.progress()?.view();
        assert_eq!(progress.points, self.points[1], "T{t} 实结发展 Pt");
        if let Some(control) = &mut without_story {
            // 两边沿用同一建设灵感随机流，单独量出 501029116 的根性增量。
            control.settle_events(
                t,
                KnownEvents::End {
                    outcome: Some(outcome),
                    events: vec![],
                },
            )?;
            assert_eq!(game.uma().five_status[3], control.uma().five_status[3] + 10);
            assert_eq!((progress.settled, progress.tickets), (600, 1));
        }
        Ok(first.unwrap_or(game.uma().skill_pt) - before)
    }
}

#[test]
fn taiwan_ten_targets_and_three_finals_pay_the_observed_rewards() -> Result<()> {
    let mut game = game_for_replay()?;
    game.use_taiwan_training()?;
    let mut rng = StdRng::seed_from_u64(31);
    let mut skill_pt = 0;
    let mut development = 0;
    for receipt in receipts()?.taiwan {
        let t = receipt.day;
        while (game.day()?, game.stage) != (t, Stage::Train) {
            known_turn(&mut game, &mut rng)?;
            assert!(game.next());
        }
        if t > 12 {
            assert_eq!(game.view().fans, Some(receipt.fans_before), "T{t} 粉丝衔接");
        }
        let action = if t < 73 { Action::TargetRace } else { Action::FinalRace };
        skill_pt += receipt.replay(&mut game, action, &mut rng)?;
        development += game.last_race().context("缺少比赛")?.development;
        assert_eq!(game.next(), t != 78, "T{t} 赛后阶段");
    }
    assert_eq!((skill_pt, development, game.view().fans), (782, 495, Some(257872)));
    Ok(())
}

#[test]
fn japan_t20_voluntary_race_separates_the_pre_race_story_and_fan_bonus() -> Result<()> {
    // 日服实录的 30322 不在卡表内。沿用回放卡组的六个槽和同档塔克，赛奖取实录净值。
    let template = game_for_replay()?;
    let deck: Vec<_> = template
        .deck()
        .iter()
        .map(|card| card.card_id * 10 + card.rank)
        .collect();
    let mut game = IslandGame::newgame(
        109001,
        &deck,
        template.base.inherit.clone(),
        &template.base.race_grades,
        template.data.clone(),
    )?;
    game.set_rule_master(20);
    let mut rng = StdRng::seed_from_u64(20);
    // 日服 T3、T12 的计划均按实录 priority 排列。第二期保持海之家 Lv1。
    let gains = [
        0, 0, 84, 90, 84, 75, 66, 84, 78, 108, 84, 60, 75, 75, 69, 81, 88, 120, 81,
    ];
    while (game.day()?, game.stage) != (20, Stage::Train) {
        let t = game.day()?;
        match game.stage {
            Stage::Plan => {
                let targets: &[u16] = match t {
                    3 => &[10610, 10110, 10310],
                    12 => &[10210, 10410, 10510, 10320, 10120],
                    _ => unreachable!("日服 T20 前没有第三次计划"),
                };
                game.choose_plan(&BuildPlan::ordered(targets)?)?;
            }
            Stage::Train => game.record_turn(t, gains[usize::from(t - 1)], matches!(t, 6 | 10 | 18))?,
            _ => known_turn(&mut game, &mut rng)?,
        }
        assert!(game.next());
    }
    let race = receipts()?.japan;
    game.set_race_entries(20, &[633])?;
    assert_eq!(game.built()?, [10120, 10210, 10320, 10410, 10510, 10610]);
    assert_eq!((race.race_fans, race.story_fans, race.fans_after), (7441, 500, 7941));
    assert_eq!(race.replay(&mut game, Action::Race, &mut rng)?, 52);
    assert_eq!(game.progress()?.view().points, 610);
    assert!(game.next());
    assert_eq!((game.day()?, game.stage), (21, Stage::Begin));
    assert_eq!(game.view().fans, Some(7941));
    Ok(())
}
