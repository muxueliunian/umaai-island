//! 比赛分项核对。用合成的非比赛事件和已知建设进度隔离尚缺数据的普通剧情。

use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai_core::Data;
use umasim::game::Game;
use umasim::search::FlatSearchGame;

use super::*;
use crate::game::events::tests::known_turn;
use crate::game::{Action, ActionOutcome, CareerFailure, KnownEvents, Stage};
use crate::testing;

fn scenario() -> Result<Experiment> {
    let path = testing::repo_root().join("tests/fixtures/experiment/tw102902.json");
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

fn start(settings: Experiment) -> Result<IslandGame> {
    let dir = testing::data_dir();
    Data::init(&dir)?;
    let cfg = Config::load_from_data_root(&dir, None)?;
    settings.start(&cfg, IslandData::load(&dir)?.into())
}

#[test]
fn bonus_and_ura_track_are_explicit_and_scope_is_closed() -> Result<()> {
    let game = start(scenario()?)?;
    let table = game.season()?;
    assert_eq!((table.race_bonus, table.fan_bonus), (31, 55));
    assert_eq!(game.uma().race_bonus, 31);
    assert_eq!(table.route.len(), 13);
    for day in [74, 76, 78] {
        let ids = game.fixed_programs(day)?;
        assert_eq!(ids.len(), 41);
        assert!(ids.into_iter().all(|id| game.program(id).is_ok_and(|p| p.grade == 100)));
    }
    let mut alternative = scenario()?;
    alternative.races.as_mut().unwrap().ura = [2001, 2101, 2201];
    let other = start(alternative)?;
    assert_eq!(other.season()?.compare(1, Scale::Upper)?.fans, 264610);
    for ids in [[2101, 2101, 2201], [2001, 0, 2201], [2001, 2101, 103]] {
        let mut invalid = scenario()?;
        invalid.races.as_mut().unwrap().ura = ids;
        assert!(start(invalid).is_err());
    }
    for json in [
        r#"{"finish":"win_without_retry","fan_scale":"1.10","ura":[2001,2101,2201]}"#,
        r#"{"finish":"unknown","fan_scale":"1.11","ura":[2001,2101,2201]}"#,
        r#"{"fan_scale":"1.00","ura":[2001,2101,2201]}"#,
        r#"{"finish":"win_without_retry","fan_scale":"1.11"}"#,
    ] {
        assert!(serde_json::from_str::<Assumptions>(json).is_err());
    }
    Ok(())
}

#[test]
fn grade_payout_draws_distinct_dimensions_and_ura_uses_round_first() -> Result<()> {
    let mut rng = StdRng::seed_from_u64(4);
    for (day, grade, count, amount, pt) in [
        (12, 900, 3, 3, 39),
        (15, 700, 3, 3, 39),
        (21, 400, 3, 3, 39),
        (38, 300, 4, 3, 45),
        (54, 200, 4, 3, 45),
        (70, 100, 5, 3, 58),
        (74, 100, 5, 13, 52),
        (76, 100, 5, 13, 78),
        (78, 100, 5, 13, 104),
    ] {
        let prize = Prize::new(day, grade, 31)?;
        let mut distinct = std::collections::BTreeSet::new();
        for _ in 0..64 {
            let before = rng.clone();
            let stats = prize.draw(&mut rng);
            assert_eq!(stats[5], pt);
            assert_eq!(stats[..5].iter().filter(|&&x| x == amount).count(), count);
            assert_eq!(stats[..5].iter().filter(|&&x| x == 0).count(), 5 - count);
            assert_eq!(rng == before, count == 5);
            distinct.insert(stats);
        }
        assert_eq!(distinct.len() > 1, count != 5);
    }
    for (day, grade) in [(78, 200), (75, 100), (23, 800), (23, 900)] {
        assert!(Prize::new(day, grade, 31).is_err());
    }
    Ok(())
}

#[test]
fn fan_floor_threshold_and_no_award_after_first_denied_entry() -> Result<()> {
    let game = start(scenario()?)?;
    let mut season = game.season()?.clone();
    assert_eq!(season.compare(1, Scale::Base)?.races[0].after, Some(1086));
    assert_eq!(season.compare(1, Scale::Upper)?.races[0].after, Some(1205));
    let t54 = season.route[6];
    assert_eq!(t54.day, 54);
    assert_eq!(t54.fans_after(30000, 55, Scale::Upper)?, 30000 + 23226);
    assert!(t54.fans_after(u32::MAX, 55, Scale::Base).is_err());
    // 合成门槛恰好是 1.11 情景的 T23 赛前粉丝。
    season.route[1].need_fans = 1205;
    let lower = season.compare(1, Scale::Base)?;
    let upper = season.compare(1, Scale::Upper)?;
    assert!(!lower.completed && upper.completed);
    assert_eq!(lower.races.len(), 2);
    assert!(!lower.races[1].eligible && lower.races[1].after.is_none());
    assert_eq!((lower.fans, lower.skill_pt), (1086, 39));
    Ok(())
}

#[test]
fn no_trial_without_explicit_settings_or_known_eligibility() -> Result<()> {
    let entry = Entry {
        schedule: Schedule::Target,
        fans: Some(1),
    };
    let game = start(scenario()?)?;
    for invalid in [
        Entry { fans: None, ..entry },
        Entry {
            schedule: Schedule::Optional,
            ..entry
        },
        Entry {
            schedule: Schedule::Required,
            ..entry
        },
        Entry {
            schedule: Schedule::Final,
            ..entry
        },
    ] {
        assert!(game.check_experiment_entry(12, invalid).is_err());
    }
    assert!(game.check_experiment_entry(12, entry).is_ok());
    assert!(game.check_experiment_entry(23, entry).is_err());
    let mut input = scenario()?;
    input.races = None;
    let missing = start(input)?;
    assert!(missing.check_experiment_entry(12, entry).is_err());
    let mut wrong = game.clone();
    wrong.record_race(RaceRecord {
        day: 12,
        program_id: 1090,
        grade: 900,
        rank: 2,
        fans: 1200,
        development: 60,
        goal: RaceGoal::Met,
    });
    let t23 = Entry { fans: Some(1200), ..entry };
    assert!(wrong.check_experiment_entry(23, t23).is_err());
    assert!(
        game.check_experiment_entry(
            74,
            Entry {
                schedule: Schedule::Final,
                ..entry
            }
        )
        .is_err()
    );
    Ok(())
}

// 在严格分项夹具上推进非赛日，只在每一场测试比赛执行前启用局前配置。
// 不用真实未来名次、粉丝或赛奖生成赛果，也不运行任何决策策略。
fn check_all(scale: Scale, end_fans: u32) -> Result<()> {
    let mut settings = scenario()?;
    settings.races.as_mut().unwrap().fan_scale = scale;
    let mut game = start(settings)?;
    let mut rng = StdRng::seed_from_u64(45);
    let mut trial = game.experiment.take();
    let mut points = 0;
    let mut development = 0;
    let schedule = [
        (12, 1090, 39, 60),
        (23, 623, 58, 61),
        (31, 162, 58, 62),
        (34, 165, 58, 62),
        (38, 103, 45, 62),
        (44, 167, 58, 62),
        (54, 3, 58, 63),
        (57, 5, 58, 63),
        (69, 77, 58, 0),
        (70, 79, 58, 0),
        (74, 2016, 52, 0),
        (76, 2116, 78, 0),
        (78, 2216, 104, 0),
    ];
    for (day, program, skill_pt, dev) in schedule {
        while (game.day()?, game.stage) != (day, Stage::Train) {
            known_turn(&mut game, &mut rng)?;
            assert!(game.next());
        }
        game.experiment = trial.take();
        let action = if day <= 72 {
            Action::TargetRace
        } else {
            Action::FinalRace
        };
        assert_eq!(game.list_actions()?, std::slice::from_ref(&action));
        if day == 23 {
            let mut missed = game.clone();
            missed.fans = Some(999);
            assert!(missed.apply_root_action(&action, &mut rng).is_err());
            missed.record_missed_target(day)?;
            assert_eq!(missed.career_failure(), Some(CareerFailure::NotEntered));
            assert!(!missed.next());
            assert_eq!(missed.race_history().len(), 1);
        }
        let preview = game.race_development_preview(&action)?;
        assert_eq!(preview, dev, "T{day} 发展 Pt 预览");
        let before = game.view().fans.context("赛前粉丝")?;
        game.apply_root_action(&action, &mut rng)?;
        assert_eq!(game.view().fans, None);
        assert!(game.next());
        let mut duplicate = game.clone();
        game.run_event_stage(day)?;
        duplicate.run_event_stage(day)?;
        assert_eq!(game, duplicate);
        game.run_event_stage(day)?;
        assert_eq!(game, duplicate);
        let Some(KnownEvents::End {
            outcome: Some(ActionOutcome::Race { result }),
            events,
        }) = game.experiment_input()
        else {
            bail!("T{day} 没有生成赛果");
        };
        assert_eq!(
            (result.program_id, result.rank, result.goal),
            (program, 1, RaceGoal::Met)
        );
        assert_eq!(game.view().fans, Some(result.fans));
        assert!(result.fans > before);
        assert_eq!(result.effects.stats[5], skill_pt);
        assert_eq!(result.development, preview);
        if day == 44 {
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].story, 501029116);
            assert_eq!(events[0].effects.stats, [0, 0, 0, 10, 0, 0]);
        } else {
            assert!(events.is_empty());
        }
        points += result.effects.stats[5];
        development += result.development;
        assert_eq!(game.next(), day != 78);
        trial = game.experiment.take();
    }
    assert_eq!((points, development, game.view().fans), (782, 495, Some(end_fans)));
    assert_eq!(game.race_history().len(), 13);
    Ok(())
}

#[test]
fn thirteen_races_share_actual_settlement_at_base_scale() -> Result<()> {
    check_all(Scale::Base, 238391)
}

#[test]
fn thirteen_races_share_actual_settlement_at_upper_scale() -> Result<()> {
    check_all(Scale::Upper, 264610)
}
