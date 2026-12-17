//! 无人岛终端。手动模式逐阶段输入已知事件，在线模式只处理当前帧。
//!
//! 用法：
//! - `island manual` 手动核对。自动跑局（默认 `island` 或 `random`）缺少已知事件时停止。
//! - `island frames [--day T]` 从标准输入读取无人岛离线帧，输出只读核对报告。
//! - `island race-check <情景.json>` 条件获胜的赛奖与两档粉丝对照。
//! - `island experiment <情景.json> [--through N]` 手选行动，仅生成情景允许的输入。
//! - `island replay <实录.json> [--through N]` 从开局连续核对到指定回合。
//! - `island online --root <目录>`：在线示例。目录含 `.portable` 时按真机目录监听，
//!   否则按回放目录读帧；回合帧还原局面后由样例训练员决策，终局帧解析后输出终局行；
//! - `island search [--seed <n>]` 在开局决策点搜索，缺少事件结果时停止。
//! - `island --version`：对齐启动器 `--version` 契约。
//!
//! 数据根由 `DATA_ROOT` 指定。当前仅用于验证装配。

mod manual;
mod recording;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use island_core::{IslandConfig, IslandData, IslandTrainer, build_game};
use umaai::Config;
use umaai::protocol::{BaseParams, FrameKind, FrameSource, connected_payload, error_payload, plugin_dir};
use umaai::runner::Runner;
use umaai_cli::frontend::{PrintFrontend, PrintOptions, Verbosity};
use umaai_cli::logging::init_logger;
use umaai_cli::render::term;
use umaai_core::Data;
use umasim::game::Game;
use umasim::search::SearchConfig;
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
    if !matches!(
        command.as_deref(),
        Some("--version" | "-V" | "--help" | "-h" | "frames")
    ) {
        eprintln!("训练行动按离线规则结算，结果仅供机制核对。");
    }
    match command.as_deref() {
        Some("--help" | "-h") => {
            println!("island manual                       手动选择计划和行动，逐阶段录入事件");
            println!("island frames [--day T]             从标准输入核对离线 JSONL 帧");
            println!("island race-check <情景>            对照两档粉丝倍率和逐场参赛条件");
            println!("island experiment <情景> [--through N]   台服雪之美人实验，手选行动");
            println!("island replay <实录> [--through N]  连续核对已知行动及阶段结果");
            println!("island [island|random]              自动跑局");
            println!("island search [--seed N]            Race 搜索");
            println!("island online --root <目录>         测试通用帧接入");
            println!("island --version                    查看版本");
            println!("自动跑局和搜索缺少已知事件时会停止。随机种子不能代替事件记录。");
            println!("{}", manual::EVENT_HELP);
            Ok(())
        }
        Some("--version" | "-V") => {
            println!("island {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("replay") => recording::run(args.collect()),
        Some("frames") => frames(args.collect()),
        Some("experiment") => manual::experiment(args.collect()),
        Some("race-check") => manual::race_check(args.collect()),
        Some("online") => run_online(args.collect()),
        Some("search") => run_search(args.collect()),
        Some(trainer) => run_game(trainer),
        None => run_game("island"),
    }
}

fn frames(args: Vec<String>) -> Result<()> {
    use island_core::game::restore::offline::inspect_frames;

    let day = match args.as_slice() {
        [] => None,
        [flag, value] if flag == "--day" => Some(value.parse::<u8>().context("游戏回合应为 1–78")?),
        _ => anyhow::bail!("用法 island frames [--day 1–78]，从标准输入读取离线 JSONL"),
    };
    let report = inspect_frames(std::io::stdin().lock(), day)?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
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
    let mut source = if plugin_dir(&root).is_dir() {
        FrameSource::open_live(&root)?
    } else {
        FrameSource::open_replay(&root)?
    };
    println!("{}", connected_payload(island_ai::SCENARIO_KEY));
    while let Some(frame) = source.next_frame(Duration::from_millis(50))? {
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

/// 搜索示例：开局训练决策点跑一次 `FlatSearch`（默认 `Race` 分配）
fn run_search(args: Vec<String>) -> Result<()> {
    let mut seed: u64 = 0;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--seed" => {
                let value = iter.next().ok_or_else(|| anyhow!("--seed 需要整数"))?;
                seed = value.parse().context("--seed 必须是 u64")?;
            }
            other => return Err(anyhow!("未知参数 {other}（search 只支持 --seed <n>）")),
        }
    }
    Data::init(DATA_ROOT)?;
    let cfg = Config::load_with_overlay_file(DATA_ROOT, ".").context("载入配置失败")?;
    let data = Arc::new(IslandData::load(DATA_ROOT).context("载入剧本数据失败")?);
    let island_cfg = IslandConfig::load_with_overlay_file(DATA_ROOT, ".").context("载入剧本配置失败")?;
    let mut game = build_game(&cfg, data)?;
    game.configure(&island_cfg);
    // 先核对开局所需的已知事件，缺少结果时不进入搜索。
    game.set_rule_master(cfg.sim.seed);
    game.run_stage(&RandomTrainer, &mut rand::SeedableRng::seed_from_u64(seed))?;
    anyhow::ensure!(game.next(), "未进入首回合行动");
    // 示例档：生产按预算调大（Race 首轮每候选至多 64 次）
    let search_cfg = SearchConfig {
        search_n: 64,
        ..SearchConfig::default()
    };
    let example = island_core::search::search_example(&game, search_cfg, seed)?;
    println!(
        "best={} idx={} n={:?} means={:?}",
        example.best_action, example.best_idx, example.candidate_n, example.candidate_means
    );
    Ok(())
}

/// 装配一局并跑到底
fn run_game(trainer_name: &str) -> Result<()> {
    // 配置两份同名不同位：默认层在数据根、覆盖层在当前目录（与引擎约定一致）
    let cfg = Config::load_with_overlay_file(DATA_ROOT, ".").context("载入配置失败")?;
    Data::init(DATA_ROOT)?;
    let data = Arc::new(IslandData::load(DATA_ROOT).context("载入剧本数据失败")?);
    let island_cfg = IslandConfig::load_with_overlay_file(DATA_ROOT, ".").context("载入剧本配置失败")?;

    let mut game = build_game(&cfg, data)?;
    game.configure(&island_cfg);
    if trainer_name == "manual" {
        return manual::run(game, cfg.sim.seed);
    }

    let consts = &Data::get()?.consts;
    let mut out = std::io::stdout();
    let opts = PrintOptions {
        verbosity: Verbosity::Normal,
        width: term::resolve_width(None),
        color: false,
    };
    let mut fe = PrintFrontend::new(&mut out, opts, consts);
    // 规则主种子由 Runner 注入（`cfg.sim.seed`）：引擎两轴与剧本策略轴都按它派生
    let mut runner = Runner::new(&cfg, &mut fe)?;
    match trainer_name {
        "island" => {
            let trainer = IslandTrainer::new(island_cfg);
            runner.run_game(game, &trainer, None)?;
        }
        "random" => {
            runner.run_game(game, &RandomTrainer, None)?;
        }
        other => {
            return Err(anyhow!("未知训练员: {other}（可选 island / random / manual）"));
        }
    }
    Ok(())
}
