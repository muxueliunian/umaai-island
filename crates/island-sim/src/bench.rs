//! 比较第二期建设计划，在 T24 评价会后统计实绩，并从各自局面续跑到终局。

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use island_core::data::Facilities;
use island_core::{Action, BuildPlan, ConstructionView, IslandConfig, IslandData, IslandGame, Stage, build_game};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai::Config;
use umaai_core::Data;
use umaai_core::gamedata::EventChoice;
use umasim::game::{Game, Trainer};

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
            // 自 T24 评价会起，各组按同一规则选择后续计划。
            if game.turn() + 1 >= 24 {
                ensure!(!actions.is_empty(), "缺少可提交的后续建设计划");
                return Ok(0);
            }
            let representative = game.representative_plan(&BuildPlan::ordered(self.targets)?)?;
            return actions
                .iter()
                .position(|action| *action == Action::Plan(representative))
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
            .or_else(|| {
                actions
                    .iter()
                    .position(|action| matches!(action, Action::Rest | Action::CampOuting))
            })
            .context("缺少可选训练或休息")
    }

    fn select_choice(&self, _: &IslandGame, _: &[Vec<EventChoice>], _: &mut StdRng) -> Result<usize> {
        Ok(0)
    }
}

fn initial_game(root: &Path) -> Result<IslandGame> {
    let dir = root.join("data");
    Data::init(&dir)?;
    let cfg = Config::load_with_overlay_file(&dir, root)?;
    let island_cfg = IslandConfig::load_with_overlay_file(&dir, root)?;
    let mut game = build_game(&cfg, IslandData::load(&dir)?.into())?;
    game.configure(&island_cfg)?;
    Ok(game)
}

// 保存预算切换及发展 Pt 清零前的建设实绩。局面停在评价会后的下一次计划决策点。
fn run_period(game: &mut IslandGame, decision: &mut StdRng, plan: &FixedPlan, end: i32) -> Result<ConstructionView> {
    while game.stage() != Stage::CheckPoint.into() {
        ensure!(game.turn() < end, "错过 T{end} 评价会");
        game.run_stage(plan, decision)?;
        ensure!(game.next(), "未到 T{end} 评价会就已终止");
    }
    ensure!(game.turn() + 1 == end, "评价会回合与 T{end} 不符");
    let progress = game.view().construction.context("缺少建设实绩")?;
    for stage in [Stage::CheckPoint, Stage::Review] {
        ensure!(game.stage() == stage.into(), "T{end} 缺少 {stage:?}");
        game.run_stage(plan, decision)?;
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
/// 每组续跑至 T78，并按种子输出终局五维、技能 Pt 和评分。
pub fn compare_plans(root: &Path, seed: u64, runs: u32, mut out: impl Write) -> Result<()> {
    ensure!(runs > 0, "样本数必须为正整数");
    let last = seed.checked_add(u64::from(runs - 1)).context("样本种子超出 u64 范围")?;
    let initial = initial_game(root)?;
    let mut totals = [Totals::default(); SECOND.len()];
    let mut pairs = 0;
    for sample in seed..=last {
        let mut shared = initial.clone();
        shared.set_rule_master(sample);
        // 本实验的训练员不抽签。决策流随局面一起分支，规则流由引擎按回合派生。
        let mut decision = StdRng::seed_from_u64(0);
        let first =
            run_period(&mut shared, &mut decision, &FIRST, 12).with_context(|| format!("种子 {sample} 首期"))?;
        if first.settled != first.budget {
            writeln!(out, "跳过种子 {sample}，首期仅取得 {} 发展 Pt", first.points)?;
            continue;
        }
        for (plan, total) in SECOND.iter().zip(&mut totals) {
            let mut branch = shared.clone();
            let mut rng = decision.clone();
            let second = run_period(&mut branch, &mut rng, plan, 24)
                .with_context(|| format!("种子 {sample} 第二期 {}", plan.name))?;
            total.record(&second, &branch);
            branch
                .run_full_game(plan, &mut rng)
                .with_context(|| format!("种子 {sample} 续跑 {}", plan.name))?;
            let day = branch.turn() + 1;
            ensure!(
                day == 78 && branch.career_failure().is_none(),
                "种子 {sample} {} 在 T{day} 终止，{:?}",
                plan.name,
                branch.career_failure()
            );
            let uma = branch.uma();
            writeln!(
                out,
                "种子 {sample} {} T{day} 终局评分 {}  技能 Pt {}  五维原值 {:?}",
                plan.name,
                uma.calc_score()?,
                uma.skill_pt,
                uma.five_status
            )?;
        }
        pairs += 1;
    }
    ensure!(pairs > 0, "首期均未满额，没有可配对的样本");
    writeln!(
        out,
        "日服 {}，首期海速耐，种子 {seed}–{last}，配对 {pairs}/{runs}",
        initial.uma().uma_id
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
    use island_core::testing;

    use super::*;

    #[test]
    fn all_plans_share_the_reviewed_root_and_stop_before_period_three() -> Result<()> {
        let mut game = initial_game(&testing::repo_root())?;
        game.set_rule_master(42);
        let mut decision = StdRng::seed_from_u64(0);
        let first = run_period(&mut game, &mut decision, &FIRST, 12)?;
        let mut built = first.plan;
        built.sort_unstable();
        assert_eq!(built, [10110, 10210, 10610]);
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
            let mut branch = game.clone();
            assert_eq!(branch, root);
            let progress = run_period(&mut branch, &mut decision.clone(), plan, 24)?;
            let representative = game.representative_plan(&BuildPlan::ordered(plan.targets)?)?;
            assert_eq!(progress.plan, representative.targets());
            assert_eq!(progress.facilities, facilities);
            assert_eq!(progress.settled, 500);
            assert!(progress.points >= 500);
            assert_eq!(branch.turn() + 1, 24);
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
        let mut shared = initial_game(&testing::repo_root())?;
        shared.set_rule_master(42);
        let mut decision = StdRng::seed_from_u64(0);
        run_period(&mut shared, &mut decision, &FIRST, 12)?;
        let halfway = [
            [10110, 10210, 10300, 10400, 10500, 10610],
            [10110, 10210, 10310, 10400, 10510, 10610],
            [10110, 10210, 10310, 10410, 10500, 10610],
        ];
        for (plan, expected) in SECOND.iter().zip(halfway) {
            let mut game = shared.clone();
            let mut rng = decision.clone();
            let mut used = false;
            let mut reached = false;
            while game.stage() != Stage::CheckPoint.into() {
                let available =
                    game.stage() == Stage::Train.into() && game.list_actions()?.contains(&Action::IslandTrain);
                game.run_stage(plan, &mut rng)?;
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
        compare_plans(&root, 42, 1, &mut first)?;
        compare_plans(&root, 42, 1, &mut repeated)?;
        assert_eq!(first, repeated);
        let text = String::from_utf8(first)?;
        assert_eq!(text.matches("T78 终局评分").count(), SECOND.len());
        assert!(text.contains("海2速2耐2\t1/1\t0/1\t"));
        assert!(text.contains("力智速耐根\t1/1\t1/1\t"));
        assert!(text.contains("力根速耐智\t1/1\t1/1\t"));
        Ok(())
    }

    #[test]
    fn invalid_sample_windows_are_rejected() {
        let root = testing::repo_root();
        assert!(compare_plans(&root, 42, 0, std::io::sink()).is_err());
        assert!(compare_plans(&root, u64::MAX, 2, std::io::sink()).is_err());
    }
}
