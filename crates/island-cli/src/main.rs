//! 无人岛手动与自动跑局。在线示例只处理当前帧。

mod manual;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use island_core::{IslandConfig, IslandData, IslandGame, IslandSearchTrainer, IslandTrainer, build_game};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai::Config;
use umaai::protocol::{BaseParams, FrameKind, FrameSource, connected_payload, error_payload, plugin_dir};
use umaai::runner::Runner;
use umaai_cli::frontend::{PrintFrontend, PrintOptions, Verbosity};
use umaai_cli::logging::init_logger;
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

/// 参数分派：版本 / 在线示例 / 跑局
fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next();
    match command.as_deref() {
        Some("--help" | "-h") => {
            println!("island manual                       手动选择计划、行动和事件选项");
            println!("island [island|random] [--seed N]   启发式或随机跑局");
            println!("island search [--seed N] [--search-n N] [--darc|--no-darc]   全程 RACE 搜索，零预算使用启发式");
            println!("island online --root <目录>         测试通用帧接入");
            println!("island --version                    查看版本");
            Ok(())
        }
        Some("--version" | "-V") => {
            println!("island {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("online") => run_online(args.collect()),
        other => run_game(other.unwrap_or("island"), args),
    }
}

// 真机超时只代表本次没有新帧，回放的空帧表示文件已读完。
fn poll_frame<T>(live: bool, mut read: impl FnMut() -> Result<Option<T>>) -> Result<Option<T>> {
    loop {
        let frame = read()?;
        if frame.is_some() || !live {
            return Ok(frame);
        }
    }
}

/// 在线示例：真机目录监听或回放目录，逐帧输出 `protocol::output` JSON 行
fn run_online(args: Vec<String>) -> Result<()> {
    let mut root: Option<PathBuf> = None;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--root" => {
                let value = iter.next().ok_or_else(|| anyhow!("--root 需要一个目录"))?;
                root = Some(PathBuf::from(value));
            }
            other => return Err(anyhow!("未知参数 {other}（online 只支持 --root <目录>）")),
        }
    }
    let root = root.unwrap_or_else(|| PathBuf::from("."));
    init_logger("warn")?;
    // 帧还原要读引擎静态表与剧本资产：与跑局同一数据根初始化（同根幂等）
    Data::init(DATA_ROOT)?;
    let cfg = Config::load_with_overlay_file(DATA_ROOT, ".").context("载入配置失败")?;
    let race_grades = cfg.race_grades()?.to_vec();
    let data = Arc::new(IslandData::load(DATA_ROOT).context("载入剧本数据失败")?);
    let island_cfg = IslandConfig::load_with_overlay_file(DATA_ROOT, ".").context("载入剧本配置失败")?;
    let scenario_id = data.scenario_id;
    let params = BaseParams {
        extra_count: cfg.inherit().extra_count,
        race_grades: &race_grades,
        friend_chara_id: 9049,
        friend_first_event: 809049001,
    };
    let live = plugin_dir(&root).is_dir();
    let mut source = if live {
        FrameSource::open_live(&root)?
    } else {
        FrameSource::open_replay(&root)?
    };
    println!("{}", connected_payload(island_ai::SCENARIO_KEY));
    while let Some(frame) = poll_frame(live, || source.next_frame(Duration::from_millis(50)))? {
        // 单帧失败不终止循环：输出错误行，宿主决定是否继续（协议口径）
        let payload = match frame.kind {
            FrameKind::ThisTurn => {
                match island_ai::decide_frame(&frame.contents, &params, &island_cfg, data.clone(), 0) {
                    Ok(value) => value,
                    Err(err) => error_payload(island_ai::SCENARIO_KEY, &format!("{err:#}")),
                }
            }
            FrameKind::FinalScore => match island_ai::final_example(&frame.contents, scenario_id) {
                Ok(value) => value,
                Err(err) => error_payload(island_ai::SCENARIO_KEY, &format!("{err:#}")),
            },
        };
        println!("{payload}");
    }
    Ok(())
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

    #[test]
    fn only_live_sources_retry_empty_polls() -> Result<()> {
        for live in [true, false] {
            let mut frames = [None, Some(7)].into_iter();
            let frame = poll_frame(live, || frames.next().context("读取次数超出预期"))?;
            assert_eq!(frame, live.then_some(7));
        }
        Ok(())
    }
}
