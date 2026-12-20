//! 无人岛手动与自动跑局。在线模式读取 URA 小黑板。

mod manual;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, ensure};
use island_core::{IslandConfig, IslandData, IslandGame, IslandSearchTrainer, IslandTrainer, build_game};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai::Config;
use umaai::runner::Runner;
use umaai_cli::frontend::{PrintFrontend, PrintOptions, Verbosity};
use umaai_cli::render::term;
use umaai_core::Data;
use umasim::game::Game;
use umasim::trainer::RandomTrainer;

/// 统一数据根（代码级配置）：引擎静态数据拷贝 + 剧本资产 + 双配置默认层
const DATA_ROOT: &str = "data";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("错误: {err:#}");
            ExitCode::FAILURE
        }
    }
}

/// 参数分派：版本 / 小黑板 / 跑局
fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next();
    match command.as_deref() {
        Some("--help" | "-h") => {
            println!("island manual                       手动选择计划、行动和事件选项");
            println!("island [island|random] [--seed N]   启发式或随机跑局");
            println!("island search [--seed N] [--search-n N] [--darc|--no-darc]   全程 RACE 搜索，零预算使用启发式");
            println!("island online [--root <目录>]       台服小黑板监听或回放，使用 online --help 查看参数");
            println!("island --version                    查看版本");
            Ok(())
        }
        Some("--version" | "-V") => {
            println!("island {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("online") => island_cli::run_online(args),
        other => run_game(other.unwrap_or("island"), args),
    }
}

#[derive(Default)]
struct RunOptions {
    seed: Option<u64>,
    search_n: Option<usize>,
    darc: Option<bool>,
}

impl RunOptions {
    fn parse(command: &str, mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut options = Self::default();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--seed" => {
                    let value = args.next().context("--seed 需要整数")?;
                    options.seed = Some(value.parse().context("--seed 必须是 u64")?);
                }
                "--search-n" if command == "search" => {
                    let value = args.next().context("--search-n 需要整数")?;
                    options.search_n = Some(value.parse().context("--search-n 必须是非负整数")?);
                }
                "--darc" | "--no-darc" if command == "search" => {
                    let value = arg == "--darc";
                    ensure!(options.darc.is_none_or(|old| old == value), "--darc 与 --no-darc 互斥");
                    options.darc = Some(value);
                }
                other => return Err(anyhow!("{command} 不支持参数 {other}")),
            }
        }
        Ok(options)
    }
}

fn run_game(command: &str, args: impl Iterator<Item = String>) -> Result<()> {
    let options = RunOptions::parse(command, args)?;
    let mut cfg = Config::load_with_overlay_file(DATA_ROOT, ".").context("载入配置失败")?;
    cfg.sim.trainer = command.to_owned();
    let seed = options.seed.unwrap_or(cfg.sim.seed);
    cfg.sim.seed = seed;
    Data::init(DATA_ROOT)?;
    let data = Arc::new(IslandData::load(DATA_ROOT).context("载入剧本数据失败")?);
    let mut island = IslandConfig::load_with_overlay_file(DATA_ROOT, ".").context("载入剧本配置失败")?;
    if let Some(n) = options.search_n {
        island.search.search_n = n;
    }
    if let Some(enabled) = options.darc {
        island.search.darc_enabled = enabled;
    }
    let mut game = build_game(&cfg, data)?;
    game.configure(&island)?;
    if command == "manual" {
        return run_manual(&cfg, game);
    }

    // 与 Runner 同源播种。直接保留终局，以读取剧本自持的失败状态。
    let start = Instant::now();
    game.set_rule_master(seed);
    let mut rng = StdRng::seed_from_u64(seed);
    match command {
        "random" => game.run_full_game(&RandomTrainer, &mut rng)?,
        "search" if island.search.search_n > 0 => {
            ensure!(cfg.search.max_depth == 0, "无人岛搜索要求 max_depth = 0");
            println!(
                "RACE 每候选 {} 次  D-ARC={}",
                island.search.search_n, island.search.darc_enabled
            );
            game.run_full_game(&IslandSearchTrainer::new(island)?, &mut rng)?;
        }
        "island" | "search" => game.run_full_game(&IslandTrainer::new(island), &mut rng)?,
        other => return Err(anyhow!("未知命令 {other}，用 --help 查看用法")),
    }
    let uma = game.uma();
    println!(
        "种子 {seed}  T{} 终局评分 {}  技能 Pt {}  五维原值 {:?}  育成失败={}  耗时 {:.3} 秒",
        game.turn() + 1,
        uma.calc_score()?,
        uma.skill_pt,
        uma.five_status,
        game.career_failed(),
        start.elapsed().as_secs_f64()
    );
    Ok(())
}

fn run_manual(cfg: &Config, game: IslandGame) -> Result<()> {
    let consts = &Data::get()?.consts;
    let mut out = std::io::stdout();
    let opts = PrintOptions {
        verbosity: Verbosity::Normal,
        width: term::resolve_width(None),
        color: false,
    };
    let mut fe = PrintFrontend::new(&mut out, opts, consts);
    let summary = Runner::new(cfg, &mut fe)?.run_game(game, &manual::ManualTrainer, None)?;
    println!(
        "T{} 终局评分 {}  技能 Pt {}  五维原值 {:?}",
        summary.turn + 1,
        summary.score,
        summary.skill_pt,
        summary.five_status
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_runs_and_search_overrides() -> Result<()> {
        let args = ["--search-n", "0", "--no-darc", "--seed", "7"];
        let options = RunOptions::parse("search", args.into_iter().map(String::from))?;
        assert_eq!(options.seed, Some(7));
        assert_eq!(options.search_n, Some(0));
        assert_eq!(options.darc, Some(false));
        assert_eq!(RunOptions::parse("search", std::iter::empty())?.darc, None);
        let enabled = RunOptions::parse("search", ["--darc".to_owned()].into_iter())?;
        assert_eq!(enabled.darc, Some(true));
        for flags in [["--darc", "--no-darc"], ["--no-darc", "--darc"]] {
            assert!(RunOptions::parse("search", flags.into_iter().map(String::from)).is_err());
        }
        for command in ["island", "random"] {
            let options = RunOptions::parse(command, ["--seed", "7"].into_iter().map(String::from))?;
            assert_eq!(options.seed, Some(7));
            assert!(RunOptions::parse(command, ["--darc".to_owned()].into_iter()).is_err());
            assert!(RunOptions::parse(command, ["--no-darc".to_owned()].into_iter()).is_err());
        }
        for invalid in [["--seed", "-1"], ["--search-n", "x"]] {
            assert!(RunOptions::parse("search", invalid.into_iter().map(String::from)).is_err());
        }
        Ok(())
    }
}
