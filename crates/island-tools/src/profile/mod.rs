//! 按整局基准装配和初始化两条随机流，沿基策轨迹停在指定决策前。

#[cfg(feature = "profile-allocs")]
mod allocs;
mod root;
mod stages;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use island_core::{Action, IslandConfig, IslandGame, IslandTrainer, Stage};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Serialize;
use umasim::game::{Game, Trainer};

use crate::bench::{Fixture, write_report};
use crate::report::Deck;

#[derive(Default, Serialize)]
struct Limits {
    max_rollout_allocs: Option<u64>,
    max_rollout_bytes: Option<u64>,
    max_preview_allocs: Option<u64>,
}

struct Options {
    profile: String,
    seed: u64,
    turn: i32,
    stage: Stage,
    repeat: u32,
    search_n: Option<usize>,
    out: Option<PathBuf>,
    limits: Limits,
}

impl Options {
    fn parse(cmd: &str, args: &[String]) -> Result<Self> {
        let mut opts = Self {
            profile: "default_tucker".into(),
            seed: 1,
            turn: 1,
            stage: Stage::Train,
            repeat: 1,
            search_n: None,
            out: None,
            limits: Limits::default(),
        };
        let mut args = args.iter();
        let mut seen = BTreeSet::new();
        let allocs = cmd == "profile-allocs";
        while let Some(arg) = args.next() {
            ensure!(seen.insert(arg), "重复参数 {arg}");
            let mut value = || {
                args.next()
                    .filter(|v| !v.starts_with("--") && !v.is_empty())
                    .with_context(|| format!("{arg} 缺少值"))
            };
            match arg.as_str() {
                "--profile" => opts.profile = value()?.clone(),
                "--out" => opts.out = Some(value()?.into()),
                "--turn" => opts.turn = value()?.parse().context("--turn 应为游戏回合")?,
                "--stage" => {
                    opts.stage = match value()?.as_str() {
                        "plan" => Stage::Plan,
                        "train" => Stage::Train,
                        _ => bail!("--stage 只接受 plan 或 train"),
                    }
                }
                "--seed" => opts.seed = value()?.parse().context("--seed 应为非负整数")?,
                "--no-darc" => {}
                "--repeat" if !allocs => opts.repeat = value()?.parse().context("--repeat 应为正整数")?,
                "--search-n" if cmd != "profile-stages" => opts.search_n = Some(value()?.parse()?),
                "--max-rollout-allocs" if allocs => opts.limits.max_rollout_allocs = Some(value()?.parse()?),
                "--max-rollout-bytes" if allocs => opts.limits.max_rollout_bytes = Some(value()?.parse()?),
                "--max-preview-allocs" if allocs => opts.limits.max_preview_allocs = Some(value()?.parse()?),
                _ => bail!("{cmd} 不支持参数 {arg}"),
            }
        }
        ensure!((1..=island_core::MAX_TURN + 1).contains(&opts.turn), "游戏回合越界");
        ensure!(
            opts.repeat > 0 && opts.search_n != Some(0),
            "重复次数与搜索预算必须为正"
        );
        Ok(opts)
    }
}

struct FixedRoot {
    initial: IslandGame,
    game: IslandGame,
    config: IslandConfig,
    actions: Vec<Action>,
    selected: usize,
    seed: u64,
}

impl FixedRoot {
    fn reach(mut initial: IslandGame, config: IslandConfig, opts: &Options) -> Result<Self> {
        let seed = opts.seed;
        initial.set_rule_master(seed);
        let mut game = initial.clone();
        let mut rng = StdRng::seed_from_u64(seed);
        let trainer = IslandTrainer::new(config.clone());
        while game.turn() + 1 != opts.turn || game.stage() != opts.stage.into() {
            game.run_stage(&trainer, &mut rng)?;
            ensure!(
                game.next() && game.turn() < opts.turn,
                "基策未到达 T{} {:?}，请检查建设窗口或生涯失败",
                opts.turn,
                opts.stage
            );
        }
        let actions = game.list_actions()?;
        let selected = trainer.select_action(&game, &actions, &mut rng)?;
        ensure!(selected < actions.len(), "基策下标越界");
        Ok(Self {
            initial,
            game,
            config,
            actions,
            selected,
            seed,
        })
    }

    fn rollout_seed(&self) -> u64 {
        !self.seed
    }
}

#[derive(Serialize)]
struct Report<'a> {
    #[serde(flatten)]
    deck: &'a Deck,
    seed: u64,
    turn: i32,
    stage: &'static str,
    repeat: u32,
    search_n: Option<usize>,
    darc_enabled: bool,
    actions_len: usize,
    policy_selected: usize,
    measurement: serde_json::Value,
}

pub(super) fn run(path: &Path, cmd: &str, args: &[String]) -> Result<()> {
    ensure!(
        cmd != "profile-allocs" || cfg!(feature = "profile-allocs"),
        "请用 --features profile-allocs 构建 island-tools"
    );
    let opts = Options::parse(cmd, args)?;
    let fixture = Fixture::load(path, &opts.profile, opts.search_n)?;
    let root = FixedRoot::reach(fixture.game, fixture.config, &opts)?;
    let (measurement, check) = match cmd {
        "profile-root" => (serde_json::to_value(root::measure(&root, opts.repeat)?)?, Ok(())),
        "profile-stages" => (serde_json::to_value(stages::measure(&root, opts.repeat)?)?, Ok(())),
        #[cfg(feature = "profile-allocs")]
        "profile-allocs" => {
            let sample = allocs::measure(&root, opts.search_n.is_some(), &opts.limits)?;
            (serde_json::to_value(&sample)?, sample.check())
        }
        _ => bail!("未知诊断命令 {cmd}"),
    };
    let report = Report {
        deck: &fixture.deck,
        seed: root.seed,
        turn: opts.turn,
        stage: if opts.stage == Stage::Plan { "plan" } else { "train" },
        repeat: opts.repeat,
        search_n: (cmd == "profile-root" || opts.search_n.is_some()).then_some(root.config.search.search_n),
        darc_enabled: root.config.search.darc_enabled,
        actions_len: root.actions.len(),
        policy_selected: root.selected,
        measurement,
    };
    write_report(opts.out.as_deref(), &report)?;
    check
}

#[cfg(test)]
mod tests;
