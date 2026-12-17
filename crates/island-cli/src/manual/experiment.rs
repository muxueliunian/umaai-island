//! 仅由显式命令启动的假设情景。行动来自终端，不向决策器提供实录轨迹。

use anyhow::{Context, Result, bail, ensure};
use island_core::{Experiment, IslandConfig, IslandData, Stage};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai::Config;
use umaai_core::Data;
use umasim::game::Game;

use super::ManualTrainer;
use crate::DATA_ROOT;

fn load(file: &str) -> Result<(Experiment, Config, IslandData)> {
    let settings = serde_json::from_slice(&std::fs::read(file).context("打开实验情景")?).context("实验情景格式错误")?;
    Data::init(DATA_ROOT)?;
    Ok((
        settings,
        Config::load_with_overlay_file(DATA_ROOT, ".")?,
        IslandData::load(DATA_ROOT)?,
    ))
}

pub(crate) fn race_check(args: Vec<String>) -> Result<()> {
    let [file] = args.as_slice() else {
        bail!("用法 island race-check <情景.json>");
    };
    let (settings, cfg, data) = load(file)?;
    let report = settings.compare_races(&cfg, data.into())?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

pub(crate) fn experiment(args: Vec<String>) -> Result<()> {
    let (file, through) = match args.as_slice() {
        [file] => (file, 78),
        [file, flag, n] if flag == "--through" => (file, n.parse::<i32>().context("截止回合不是整数")?),
        _ => bail!("用法 island experiment <情景.json> [--through 1–78]"),
    };
    ensure!((1..=78).contains(&through), "截止回合必须在 1–78");
    let (settings, cfg, data) = load(file)?;
    let mut game = settings.start(&cfg, data.into())?;
    game.configure(&IslandConfig::load_with_overlay_file(DATA_ROOT, ".")?);
    let mut decision = StdRng::seed_from_u64(game.rule_master().context("缺少实验种子")?);
    println!("台服 102902 条件实验。行动和计划手选。未建模条件剧情不计入，不作实机成绩预测。");
    println!("截止指定日 End，不含当日之后的评价与下期计划。");
    loop {
        let day = game.turn() + 1;
        let stage = game.stage();
        let event = stage == Stage::Begin.into() || stage == Stage::End.into();
        game.run_stage(&ManualTrainer, &mut decision)
            .with_context(|| format!("T{day} {stage:?} 实验停止"))?;
        if event {
            println!(
                "T{day} {}",
                serde_json::to_string(game.experiment_input().context("实验输入未登记")?)?
            );
        }
        if let Some(reason) = game.career_failure() {
            println!("T{day} 育成失败 {reason:?}");
            return Ok(());
        }
        if day == through && stage == Stage::End.into() {
            println!(
                "T{day} 行动及 End 已核对，粉丝 {:?}，技能 Pt {}",
                game.view().fans,
                game.uma().skill_pt
            );
            return Ok(());
        }
        ensure!(game.next(), "T{day} {stage:?} 意外中止，未到指定终点");
    }
}
