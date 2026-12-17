//! 台服 12 月 17 日卡组的第二期建设对照。只比较 T24 评价会后的局面。

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use island_core::data::Facilities;
use island_core::{Action, ConstructionView, IslandConfig, IslandData, IslandGame, Stage, build_game};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai::Config;
use umaai_core::Data;
use umaai_core::gamedata::EventChoice;
use umasim::game::{Game, Trainer};
use umasim::search::FlatSearchGame;

const UMA: u32 = 102902;
const CARDS: [u32; 6] = [302604, 300624, 302634, 300194, 300440, 302574];

struct FixedPlan {
    name: &'static str,
    targets: &'static [u16],
}

const FIRST: FixedPlan = FixedPlan {
    name: "海速耐",
    targets: &[10610, 10110, 10210],
};
const SECOND: [FixedPlan; 3] = [
    FixedPlan {
        name: "海2速2耐2",
        targets: &[10620, 10120, 10220],
    },
    FixedPlan {
        name: "力智速耐根",
        targets: &[10310, 10510, 10120, 10220, 10410],
    },
    FixedPlan {
        name: "力根速耐智",
        targets: &[10310, 10410, 10120, 10220, 10510],
    },
];

// 仅供本次对照。训练决策只读当前合法行动和成功预览，同分取第一项。
impl Trainer<IslandGame> for FixedPlan {
    fn select_action(&self, game: &IslandGame, actions: &[Action], _: &mut StdRng) -> Result<usize> {
        if game.stage() == Stage::Plan.into() {
            return actions
                .iter()
                .position(|action| matches!(action, Action::Plan(plan) if plan.targets() == self.targets))
                .with_context(|| format!("T{} 无法提交计划 {}", game.turn() + 1, self.name));
        }
        if actions.len() == 1 {
            return Ok(0);
        }
        if let Some(index) = actions.iter().position(|action| *action == Action::IslandTrain) {
            return Ok(index);
        }
        let mut best = None;
        for (index, action) in actions.iter().enumerate() {
            if matches!(action, Action::Train(_)) {
                let preview = game.training_preview(action)?;
                let gain = preview.lower.iter().chain(&preview.upper).sum::<i32>();
                if preview.failure_rate == 0 && best.is_none_or(|(_, score)| gain > score) {
                    best = Some((index, gain));
                }
            }
        }
        best.map(|(index, _)| index)
            .or_else(|| actions.iter().position(|action| *action == Action::Rest))
            .context("缺少可选训练或休息")
    }

    fn select_choice(&self, _: &IslandGame, _: &[Vec<EventChoice>], _: &mut StdRng) -> Result<usize> {
        Ok(0)
    }
}

fn initial_game(root: &Path) -> Result<IslandGame> {
    let dir = root.join("data");
    Data::init(&dir)?;
    let mut cfg = Config::load_with_overlay_file(&dir, root)?;
    cfg.sim.uma = UMA;
    cfg.sim.cards = CARDS.to_vec();
    let island_cfg = IslandConfig::load_with_overlay_file(&dir, root)?;
    let mut game = build_game(&cfg, IslandData::load(&dir)?.into())?;
    game.configure(&island_cfg);
    game.use_taiwan_training()?;
    Ok(game)
}

// 保存预算切换及发展 Pt 清零前的建设实绩。局面停在评价会后的下一次计划决策点。
fn run_period(
    game: &mut IslandGame,
    decision: &mut StdRng,
    plan: &FixedPlan,
    end: i32,
    mut advance: impl FnMut(&mut IslandGame, &FixedPlan, &mut StdRng) -> Result<()>,
) -> Result<ConstructionView> {
    while game.stage() != Stage::CheckPoint.into() {
        ensure!(game.turn() < end, "错过 T{end} 评价会");
        advance(game, plan, decision)?;
        ensure!(game.next(), "未到 T{end} 评价会就已终止");
    }
    ensure!(game.turn() + 1 == end, "评价会回合与 T{end} 不符");
    let progress = game.view().construction.context("缺少建设实绩")?;
    for stage in [Stage::CheckPoint, Stage::Review] {
        ensure!(game.stage() == stage.into(), "T{end} 缺少 {stage:?}");
        advance(game, plan, decision)?;
        ensure!(game.next(), "T{end} 评价会提前结束");
    }
    ensure!(game.stage() == Stage::Plan.into(), "T{end} 未进入计划决策点");
    Ok(progress)
}

#[derive(Clone, Copy, Default)]
struct Totals {
    full: u32,
    opened: u32,
    development: u64,
    stats: i64,
    skill: i64,
    vital: i64,
}

impl Totals {
    fn record(&mut self, before: &ConstructionView, after: &IslandGame) {
        let opened = before.facilities[..5]
            .iter()
            .zip(Facilities::INITIAL)
            .all(|(&built, initial)| built != initial);
        self.full += u32::from(before.settled == before.budget);
        self.opened += u32::from(opened);
        self.development += u64::from(before.points);
        let uma = after.uma();
        self.stats += uma.five_status.into_iter().map(i64::from).sum::<i64>();
        self.skill += i64::from(uma.skill_pt);
        self.vital += i64::from(uma.vital);
    }

    fn write_row(&self, out: &mut impl Write, name: &str, pairs: u32, baseline: &Self) -> Result<()> {
        let n = f64::from(pairs);
        writeln!(
            out,
            "{name}\t{}/{}\t{}/{}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:+.2}\t{:+.2}\t{:+.2}",
            self.full,
            pairs,
            self.opened,
            pairs,
            self.development as f64 / n,
            self.stats as f64 / n,
            self.skill as f64 / n,
            self.vital as f64 / n,
            (self.stats - baseline.stats) as f64 / n,
            (self.skill - baseline.skill) as f64 / n,
            (self.vital - baseline.vital) as f64 / n,
        )?;
        Ok(())
    }
}

/// 从工作区 `root` 读取静态数据和配置覆盖层，逐个模拟从 `seed` 开始的 `runs` 个连续种子。
///
/// 三组使用同一 T12 局面与后续共同随机数。首期未满额时整组跳过，第二期未满额仍计入。
/// 写出实际建设比例、均值及相对海之家 Lv2 组的配对均差。样本为空或种子越界时报错。
/// 缺少当前阶段的已知事件结果时中止，并报告种子和期次。
pub fn compare_plans(root: &Path, seed: u64, runs: u32, out: impl Write) -> Result<()> {
    compare_plans_with(root, seed, runs, out, IslandGame::run_stage::<FixedPlan>)
}

fn compare_plans_with(
    root: &Path,
    seed: u64,
    runs: u32,
    mut out: impl Write,
    mut advance: impl FnMut(&mut IslandGame, &FixedPlan, &mut StdRng) -> Result<()>,
) -> Result<()> {
    ensure!(runs > 0, "样本数必须为正整数");
    let last = seed.checked_add(u64::from(runs - 1)).context("样本种子超出 u64 范围")?;
    let initial = initial_game(root)?;
    let mut totals = [Totals::default(); SECOND.len()];
    let mut pairs = 0;
    for sample in seed..=last {
        let mut shared = initial.fork_for_rollout(sample);
        // 本实验的训练员不抽签。决策流随局面一起分支，规则流由引擎按回合派生。
        let mut decision = StdRng::seed_from_u64(0);
        let first = run_period(&mut shared, &mut decision, &FIRST, 12, &mut advance)
            .with_context(|| format!("种子 {sample} 首期"))?;
        if first.settled != first.budget {
            writeln!(out, "跳过种子 {sample}，首期仅取得 {} 发展 Pt", first.points)?;
            continue;
        }
        for (plan, total) in SECOND.iter().zip(&mut totals) {
            let mut branch = shared.fork_for_rollout(sample);
            let second = run_period(&mut branch, &mut decision.clone(), plan, 24, &mut advance)
                .with_context(|| format!("种子 {sample} 第二期 {}", plan.name))?;
            total.record(&second, &branch);
        }
        pairs += 1;
    }
    ensure!(pairs > 0, "首期均未满额，没有可配对的样本");
    writeln!(
        out,
        "台服 {UMA} {CARDS:?}，首期海速耐，种子 {seed}–{last}，配对 {pairs}/{runs}"
    )?;
    writeln!(
        out,
        "T24 评价会后均值，发展 Pt 取清零前实绩，Δ 为相对海2速2耐2的配对均差"
    )?;
    writeln!(
        out,
        "计划\t满额\t五项全开\t发展 Pt\t五维原值和\t技能 Pt\t体力\tΔ五维\tΔ技能 Pt\tΔ体力"
    )?;
    for (plan, total) in SECOND.iter().zip(&totals) {
        total.write_row(&mut out, plan.name, pairs, &totals[0])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use island_core::{ActionOutcome, EventEffects, FixedEvent, KnownEvents, RaceGoal, RaceResult, testing};

    use super::*;

    // 三个分支共用台服 102902 的两场实录。只补事件输入，计划与行动仍由 FixedPlan 选择。
    fn target_result(day: u8) -> Result<ActionOutcome> {
        let (program_id, fans, stats, development) = match day {
            12 => (1090, 1151, [0, 0, 3, 3, 3, 39], 60),
            23 => (623, 11629, [3, 3, 3, 3, 3, 58], 61),
            _ => anyhow::bail!("T{day} 缺少目标赛实录"),
        };
        Ok(ActionOutcome::Race {
            result: RaceResult {
                program_id,
                rank: 1,
                fans,
                effects: EventEffects {
                    stats,
                    bonds: vec![(6, 4)],
                    ..Default::default()
                },
                development,
                goal: RaceGoal::Met,
            },
        })
    }

    fn fixture_stages() -> impl FnMut(&mut IslandGame, &FixedPlan, &mut StdRng) -> Result<()> {
        let mut pending = None;
        move |game, plan, decision| {
            let day = u8::try_from(game.turn() + 1)?;
            let events = Vec::new();
            let input = if game.stage() == Stage::Begin.into() {
                KnownEvents::Begin {
                    fixed: (day == 1).then_some(FixedEvent::Debut),
                    events,
                }
            } else if game.stage() == Stage::End.into() {
                KnownEvents::End {
                    outcome: pending.take(),
                    events,
                }
            } else if game.stage() == Stage::Train.into() {
                if day == 12 {
                    game.set_fan_count(day, 1)?;
                }
                let actions = game.list_actions()?;
                let index = plan.select_action(game, &actions, decision)?;
                let action = actions.get(index).context("训练员返回的动作下标越界")?;
                game.apply_root_action(action, decision)?;
                pending = match action {
                    Action::TargetRace => Some(target_result(day)?),
                    Action::Rest => Some(ActionOutcome::Rest {
                        effects: EventEffects {
                            vital: 50,
                            ..Default::default()
                        },
                    }),
                    _ => None,
                };
                return Ok(());
            } else {
                return game.run_stage(plan, decision);
            };
            game.settle_events(day, input)
        }
    }

    #[test]
    fn all_plans_share_the_reviewed_root_and_stop_before_period_three() -> Result<()> {
        let mut game = initial_game(&testing::repo_root())?.fork_for_rollout(42);
        let mut decision = StdRng::seed_from_u64(0);
        let first = run_period(&mut game, &mut decision, &FIRST, 12, fixture_stages())?;
        assert_eq!(first.plan, FIRST.targets);
        assert_eq!((game.race_history().len(), game.view().fans), (1, Some(1151)));
        assert_eq!(first.facilities, [10110, 10210, 10300, 10400, 10500, 10610]);
        let reviewed = game.view().construction.context("缺少首期结果")?;
        assert_eq!(reviewed.last_result, Some((1, 2)));
        assert_eq!((reviewed.budget, reviewed.points), (500, 0));
        assert!(reviewed.plan.is_empty());

        let root = game.clone();
        let expected = [
            [10120, 10220, 10300, 10400, 10500, 10620],
            [10120, 10220, 10310, 10410, 10510, 10610],
            [10120, 10220, 10310, 10410, 10510, 10610],
        ];
        for (plan, facilities) in SECOND.iter().zip(expected) {
            let mut branch = game.fork_for_rollout(42);
            assert_eq!(branch, root);
            let progress = run_period(&mut branch, &mut decision.clone(), plan, 24, fixture_stages())?;
            assert_eq!(progress.plan, plan.targets);
            assert_eq!(progress.facilities, facilities);
            assert_eq!(progress.settled, 500);
            assert!(progress.points >= 500);
            assert_eq!(branch.turn() + 1, 24);
            assert_eq!((branch.race_history().len(), branch.view().fans), (2, Some(11629)));
            let after = branch.view().construction.context("缺少第二期结果")?;
            assert_eq!(after.last_result, Some((2, 2)));
            assert_eq!((after.budget, after.points), (600, 0));
            assert!(after.plan.is_empty());
            assert_eq!(game, root);
        }
        Ok(())
    }

    #[test]
    fn second_period_spends_available_tickets_and_keeps_distinct_halfway_prefixes() -> Result<()> {
        let mut shared = initial_game(&testing::repo_root())?.fork_for_rollout(42);
        let mut decision = StdRng::seed_from_u64(0);
        run_period(&mut shared, &mut decision, &FIRST, 12, fixture_stages())?;
        let halfway = [
            [10110, 10210, 10300, 10400, 10500, 10610],
            [10110, 10210, 10310, 10400, 10510, 10610],
            [10110, 10210, 10310, 10410, 10500, 10610],
        ];
        for (plan, expected) in SECOND.iter().zip(halfway) {
            let mut game = shared.fork_for_rollout(42);
            let mut rng = decision.clone();
            let mut advance = fixture_stages();
            let mut used = false;
            let mut reached = false;
            while game.stage() != Stage::CheckPoint.into() {
                let available =
                    game.stage() == Stage::Train.into() && game.list_actions()?.contains(&Action::IslandTrain);
                advance(&mut game, plan, &mut rng)?;
                let progress = game.view().construction.context("缺少建设状态")?;
                if available {
                    assert_eq!(progress.tickets, 0);
                    used = true;
                }
                if progress.settled == 200 {
                    assert_eq!(progress.facilities, expected);
                    reached = true;
                }
                assert!(game.next());
            }
            assert!(used && reached, "计划 {} 未覆盖用券和前半线", plan.name);
        }
        Ok(())
    }

    #[test]
    fn paired_report_is_reproducible_and_counts_built_facilities() -> Result<()> {
        let root = testing::repo_root();
        let mut first = Vec::new();
        let mut repeated = Vec::new();
        compare_plans_with(&root, 42, 1, &mut first, fixture_stages())?;
        compare_plans_with(&root, 42, 1, &mut repeated, fixture_stages())?;
        assert_eq!(first, repeated);
        let text = String::from_utf8(first)?;
        assert!(text.contains("海2速2耐2\t1/1\t0/1\t"));
        assert!(text.contains("力智速耐根\t1/1\t1/1\t"));
        assert!(text.contains("力根速耐智\t1/1\t1/1\t"));
        Ok(())
    }

    #[test]
    fn missing_begin_record_stops_the_comparison_before_any_report() {
        let mut output = Vec::new();
        let error = compare_plans(&testing::repo_root(), 42, 1, &mut output).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("种子 42 首期"), "{message}");
        assert!(message.contains("T1 缺少 Begin 事件实录"), "{message}");
        assert!(output.is_empty());
    }

    #[test]
    fn invalid_sample_windows_are_rejected() {
        let root = testing::repo_root();
        assert!(compare_plans(&root, 42, 0, std::io::sink()).is_err());
        assert!(compare_plans(&root, u64::MAX, 2, std::io::sink()).is_err());
    }
}
