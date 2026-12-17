//! 复播 docs/run-2026-12-17.md 的建设过程，只保留各阶段所需的数值。

use anyhow::{Context, Result};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai::Config;
use umaai_core::Data;
use umasim::game::Game;
use umasim::search::FlatSearchGame;
use umasim::trainer::RandomTrainer;

use crate::game::{Action, BuildPlan, Stage};
use crate::{IslandData, build_game, testing};

// 每行一期。含比赛与外出事件，期末取提交评价会前的实结。T61 起不再获得发展 Pt。
pub(in crate::game) const GAINS: [[u16; 12]; 5] = [
    [0, 0, 78, 78, 0, 84, 75, 84, 0, 93, 72, 60],
    [88, 81, 88, 88, 81, 116, 69, 88, 75, 105, 61, 82],
    [85, 92, 117, 92, 128, 117, 62, 80, 109, 62, 109, 136],
    [93, 62, 85, 117, 0, 85, 136, 62, 99, 80, 117, 117],
    [113, 121, 153, 121, 96, 63, 0, 153, 63, 103, 89, 113],
];
pub(in crate::game) const SPENT: [u8; 12] = [7, 15, 18, 22, 29, 36, 43, 51, 56, 65, 66, 71];

// 独立记录行动前面板读数，避免用输入累加生成预期。
const POINTS: [[u32; 12]; 5] = [
    [0, 0, 0, 78, 156, 156, 240, 315, 399, 399, 492, 564],
    [0, 88, 169, 257, 345, 426, 542, 611, 699, 774, 879, 940],
    [0, 85, 177, 294, 386, 514, 631, 693, 773, 882, 944, 1053],
    [0, 93, 155, 240, 357, 357, 442, 578, 640, 739, 819, 936],
    [0, 113, 234, 387, 508, 604, 667, 667, 820, 883, 986, 1075],
];
const BUDGETS: [u16; 6] = [400, 500, 600, 600, 800, 0];
const TOTALS: [u32; 5] = [624, 1022, 1189, 1053, 1188];
const VITAL: [(i32, i32); 5] = [(50, 70), (59, 79), (43, 68), (64, 89), (69, 99)];

pub(in crate::game) fn plan(t: u8) -> &'static [u16] {
    match t {
        3..=12 => &[10610, 10110, 10210],
        13..=24 => &[10620, 10120, 10220],
        25..=36 => &[10630, 10410, 10310, 10132],
        37..=48 => &[10142, 10231, 10320, 10420, 10510],
        49..=60 => &[10152, 10241, 10331, 10431],
        _ => &[],
    }
}

pub(in crate::game) fn tickets(t: u8) -> Option<u8> {
    // 合宿和 URA 的 shima_training_info 为 []，实录无法给出这些面板的库存。
    match t {
        37..=40 | 61..=64 | 73..=78 => None,
        7 | 11..=22 | 29 | 31..=36 | 41..=43 | 45..=51 | 53..=60 | 67..=71 => Some(1),
        65 => Some(3),
        66 => Some(2),
        _ => Some(0),
    }
}

fn facilities(t: u8) -> [u16; 6] {
    match t {
        1..=6 => [10100, 10200, 10300, 10400, 10500, 10600],
        7..=10 => [10100, 10200, 10300, 10400, 10500, 10610],
        11..=18 => [10110, 10210, 10300, 10400, 10500, 10610],
        19..=28 => [10120, 10220, 10300, 10400, 10500, 10620],
        29..=30 => [10120, 10220, 10300, 10400, 10500, 10630],
        31..=40 => [10132, 10220, 10310, 10410, 10500, 10630],
        41..=44 => [10142, 10231, 10310, 10410, 10500, 10630],
        45..=52 => [10142, 10231, 10320, 10420, 10510, 10630],
        53..=56 => [10152, 10241, 10320, 10420, 10510, 10630],
        _ => [10152, 10241, 10331, 10431, 10510, 10630],
    }
}

fn stages(t: u8) -> &'static [Stage] {
    use Stage::*;
    match t {
        3 => &[Begin, Plan, Train, End],
        12 | 24 | 36 | 48 => &[Begin, Train, End, CheckPoint, Review, Plan],
        60 => &[Begin, Train, End, CheckPoint, Review],
        _ => &[Begin, Train, End],
    }
}

fn construction_line(t: u8, stage: Stage) -> Option<u16> {
    match (stage, t) {
        (Stage::End, 6 | 15) => Some(200),
        (Stage::End, 28) | (Stage::Begin, 41) => Some(300),
        (Stage::End, 10 | 52) => Some(400),
        (Stage::End, 18) => Some(500),
        (Stage::End, 30 | 44) => Some(600),
        (Stage::End, 56) => Some(800),
        _ => None,
    }
}

pub(in crate::game) fn game_for_replay() -> Result<crate::game::IslandGame> {
    let dir = testing::data_dir();
    Data::init(&dir)?;
    let mut cfg = Config::load_from_data_root(&dir, None)?;
    cfg.sim.uma = 102902;
    cfg.sim.cards = vec![302604, 300624, 302634, 300194, 300440, 302574];
    let mut game = build_game(&cfg, IslandData::load(&dir)?.into())?;
    game.set_rule_master(cfg.sim.seed);
    Ok(game)
}

#[test]
fn replay_construction_through_the_last_ura_race() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut rng = StdRng::seed_from_u64(7);

    for t in 1..=78u8 {
        let period = usize::from((t - 1) / 12).min(5);
        let day = usize::from((t - 1) % 12);
        let (gain, points) = if t <= 60 {
            (GAINS[period][day], POINTS[period][day])
        } else {
            (0, 0)
        };
        let spent = SPENT.contains(&t);
        for &stage in stages(t) {
            assert_eq!(game.turn() + 1, i32::from(t), "T{t} {stage:?}");
            assert_eq!(game.stage, stage, "T{t}");
            let before = game.view().construction.context("缺少阶段开始时的建设状态")?;
            match stage {
                Stage::Plan => {
                    // 实录按设施编号传输，实际建设顺序由 priority 决定。
                    let targets = plan(if t == 3 { t } else { t + 1 });
                    let mut rows: Vec<_> = (1u8..).zip(targets.iter().copied()).collect();
                    rows.sort_unstable_by_key(|&(_, target)| target);
                    game.apply_root_action(&Action::Plan(BuildPlan::from_priorities(&rows)?), &mut rng)?;
                }
                Stage::Train => {
                    assert_eq!(before.deck_id, 3, "T{t}");
                    assert_eq!(before.budget, BUDGETS[period], "T{t}");
                    assert_eq!(before.plan, plan(t), "T{t}");
                    assert_eq!(before.points, points, "T{t}");
                    assert_eq!(before.facilities, facilities(t), "T{t}");
                    if let Some(n) = tickets(t) {
                        assert_eq!(before.tickets, n, "T{t}");
                    }
                    game.record_turn(t, gain, spent)?;
                }
                _ => {
                    if stage == Stage::CheckPoint {
                        // 本测试只复播建设，评价前体力直接使用实录值。
                        game.uma_mut().max_vital = 100;
                        game.uma_mut().vital = VITAL[period].0;
                    }
                    game.run_fixture_stage(&RandomTrainer, &mut rng)?;
                }
            }
            let after = game.view().construction.context("缺少阶段结束时的建设状态")?;
            match stage {
                Stage::Train => {
                    assert_eq!(after.points, points + u32::from(gain), "T{t} 实结");
                    assert_eq!(after.facilities, before.facilities, "T{t} 建设事件前");
                    assert_eq!(after.settled, before.settled, "T{t} 建设事件前");
                    if let Some(n) = tickets(t) {
                        assert_eq!(after.tickets + u8::from(spent), n, "T{t} 扣券");
                    }
                }
                Stage::End | Stage::Begin => {
                    if let Some(line) = construction_line(t, stage) {
                        assert!(before.settled < line, "T{t} {stage:?} 提前结算");
                        assert_eq!(after.settled, line, "T{t} {stage:?}");
                        assert_eq!(before.tickets, 0, "T{t} 建设发券前");
                        assert_eq!(after.tickets, 1, "T{t} 建设发券");
                        assert_eq!(after.facilities, facilities(t + u8::from(stage == Stage::End)), "T{t}");
                    } else {
                        // 包括 T40 合宿过线，直到 T41 Begin 才建成。
                        assert_eq!(after.settled, before.settled, "T{t} {stage:?}");
                        assert_eq!(after.facilities, before.facilities, "T{t} {stage:?}");
                    }
                    if (stage, t) == (Stage::Begin, 65) {
                        assert_eq!(after.tickets, before.tickets + 2);
                    }
                }
                Stage::CheckPoint => {
                    assert_eq!(after.points, TOTALS[period], "T{t} 提交评价");
                    assert_eq!(after.budget, BUDGETS[period + 1], "T{t}");
                    assert!(after.plan.is_empty());
                    assert_eq!(after.settled, 0);
                    assert_eq!(after.last_result, before.last_result, "T{t} 评价结果尚未生效");
                    assert_eq!(game.uma().vital, VITAL[period].0);
                }
                Stage::Review => {
                    assert_eq!(after.points, 0, "T{t} 评价结算");
                    assert_eq!(after.last_result, Some((t / 12, 2)));
                    assert_eq!(game.uma().vital, VITAL[period].1);
                }
                Stage::Plan => assert_eq!(after.plan, plan(if t == 3 { t } else { t + 1 })),
            }
            assert_eq!(game.next(), (t, stage) != (78, Stage::End), "T{t} {stage:?}");
        }
    }
    Ok(())
}
