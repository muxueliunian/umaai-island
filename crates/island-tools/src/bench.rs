//! 各档共用只读资产。每局独立创建训练员、决策流和规则流。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail, ensure};
use island_core::config::SCENARIO_CONFIG_FILE;
use island_core::search::ObservedSearch;
use island_core::{IslandConfig, IslandData, IslandGame, IslandSearchTrainer, IslandTrainer};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Serialize;
use umaai::Config;
use umaai_core::Data;
use umasim::game::{Game, InheritInfo};
use umasim::trainer::RandomTrainer;

use crate::Server;
use crate::report::{Deck, Profile, Run, validate_deck};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Trainer {
    Random,
    Island,
    Search,
}

struct Options {
    server: Server,
    decks: PathBuf,
    profile: String,
    trainer: Trainer,
    seed: u64,
    runs: u32,
    threads: Option<usize>,
    search_n: Option<usize>,
    search_stats: bool,
    darc: Option<bool>,
    overlay: Option<PathBuf>,
    out: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            server: Server::Jp,
            decks: "benchmark/decks.json".into(),
            profile: "all".into(),
            trainer: Trainer::Island,
            seed: 1,
            runs: 1,
            threads: None,
            search_n: None,
            search_stats: false,
            darc: None,
            overlay: None,
            out: None,
        }
    }
}

impl Options {
    fn selected_decks(&self, root: &Path) -> Result<Vec<Deck>> {
        decks(&root.join(&self.decks), &self.profile)
    }

    fn parse(args: &[String]) -> Result<Self> {
        let mut options = Self::default();
        let mut seen = BTreeSet::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            ensure!(seen.insert(arg), "重复参数 {arg}");
            let mut value = || {
                args.next()
                    .filter(|v| !v.starts_with("--") && !v.is_empty())
                    .with_context(|| format!("{arg} 缺少值"))
            };
            match arg.as_str() {
                "--server" => {
                    options.server = match value()?.as_str() {
                        "jp" => Server::Jp,
                        "tw" => Server::Tw,
                        other => bail!("未知服别 {other}，仅支持 jp 或 tw"),
                    }
                }
                "--decks" => options.decks = value()?.into(),
                "--profile" => options.profile = value()?.clone(),
                "--trainer" => {
                    options.trainer = match value()?.as_str() {
                        "random" => Trainer::Random,
                        "island" => Trainer::Island,
                        "search" => Trainer::Search,
                        other => bail!("未知训练员 {other}"),
                    }
                }
                "--seed" => options.seed = value()?.parse().context("--seed 应为非负整数")?,
                "--runs" => options.runs = value()?.parse().context("--runs 应为正整数")?,
                "--threads" => options.threads = Some(value()?.parse().context("--threads 应为正整数")?),
                "--search-stats" => options.search_stats = true,
                "--search-n" => options.search_n = Some(value()?.parse().context("--search-n 应为非负整数")?),
                "--darc" | "--no-darc" => {
                    ensure!(options.darc.is_none(), "--darc 与 --no-darc 互斥");
                    options.darc = Some(arg == "--darc");
                }
                "--island-config" => options.overlay = Some(value()?.into()),
                "--out" => options.out = Some(value()?.into()),
                _ => bail!("bench 未知参数 {arg}"),
            }
        }
        ensure!(options.runs > 0 && options.threads != Some(0), "局数和线程数必须为正");
        ensure!(
            options.trainer == Trainer::Search
                || (!options.search_stats && options.search_n.is_none() && options.darc.is_none()),
            "搜索参数只适用于 --trainer search"
        );
        options
            .seed
            .checked_add(u64::from(options.runs - 1))
            .context("种子范围溢出")?;
        Ok(options)
    }
}

fn decks(path: &Path, selected: &str) -> Result<Vec<Deck>> {
    let bytes = fs::read(path).with_context(|| format!("读取 {} 失败", path.display()))?;
    let mut decks: Vec<Deck> = serde_json::from_slice(&bytes).context("解析卡组失败")?;
    let mut names = BTreeSet::new();
    for deck in &decks {
        let name = &deck.profile;
        ensure!(
            !name.trim().is_empty() && name != "all" && names.insert(name),
            "档位重复或无效 {name}"
        );
        validate_deck(deck.uma_id, deck.cards).with_context(|| format!("档位 {name}"))?;
    }
    decks.retain(|deck| selected == "all" || deck.profile == selected);
    ensure!(!decks.is_empty(), "没有档位 {selected}");
    Ok(decks)
}

#[derive(Serialize)]
struct Settings {
    scenario_id: u32,
    server: Server,
    trainer: Trainer,
    seed: u64,
    runs: u32,
    threads: usize,
    search_n: usize,
    darc_enabled: bool,
    inherit: InheritInfo,
    race_grades: Vec<i32>,
    island_config: String,
    island_overlay: Option<String>,
}

struct Experiment {
    data: Arc<IslandData>,
    config: IslandConfig,
    settings: Settings,
    search_stats: bool,
}

impl Experiment {
    fn load(root: &Path, options: &Options) -> Result<Self> {
        let dir = root.join("data");
        Data::init(&dir)?;
        let data = Arc::new(IslandData::load(&dir)?);
        let engine = Config::load_from_data_root(&dir, None)?;
        let island_config = fs::read_to_string(dir.join(SCENARIO_CONFIG_FILE))?;
        let island_overlay = options
            .overlay
            .as_ref()
            .map(|path| fs::read_to_string(path).with_context(|| format!("读取 {} 失败", path.display())))
            .transpose()?;
        let mut config = IslandConfig::parse(&island_config, island_overlay.as_deref())?;
        if let Some(n) = options.search_n {
            config.search.search_n = n;
        }
        if let Some(enabled) = options.darc {
            config.search.darc_enabled = enabled;
        }
        let searching = options.trainer == Trainer::Search && config.search.search_n > 0;
        ensure!(
            !searching || engine.search.max_depth == 0,
            "无人岛搜索要求 max_depth = 0"
        );
        ensure!(
            !options.search_stats || (searching && !config.search.darc_enabled),
            "--search-stats 要求正预算且关闭 D-ARC"
        );
        // RACE 在局内并行，默认只派一局，显式 --threads 控制局间并发。
        let threads = match (options.threads, searching) {
            (Some(n), _) => n,
            (None, true) => 1,
            (None, false) => thread::available_parallelism().map_or(1, usize::from),
        };
        let settings = Settings {
            scenario_id: data.scenario_id,
            server: options.server,
            trainer: options.trainer,
            seed: options.seed,
            runs: options.runs,
            threads: threads.min(options.runs as usize),
            search_n: if searching { config.search.search_n } else { 0 },
            darc_enabled: searching && config.search.darc_enabled,
            inherit: engine.inherit(),
            race_grades: engine.race_grades()?.to_vec(),
            island_config,
            island_overlay,
        };
        Ok(Self {
            data,
            config,
            settings,
            search_stats: options.search_stats,
        })
    }

    fn game(&self, deck: &Deck) -> Result<IslandGame> {
        let mut game = IslandGame::newgame(
            deck.uma_id,
            &deck.cards,
            self.settings.inherit.clone(),
            &self.settings.race_grades,
            self.data.clone(),
        )?;
        self.settings.server.configure_new_game(&mut game)?;
        game.configure(&self.config)?;
        Ok(game)
    }

    fn one(&self, deck: &Deck, seed: u64) -> Result<Run> {
        let mut game = self.game(deck)?;
        let start = Instant::now();
        game.set_rule_master(seed);
        let mut rng = StdRng::seed_from_u64(seed);
        let mut search_stats = None;
        match self.settings.trainer {
            Trainer::Random => game.run_full_game(&RandomTrainer, &mut rng)?,
            Trainer::Search if self.search_stats => {
                search_stats = Some(ObservedSearch::run_game(self.config.clone(), &mut game, &mut rng)?);
            }
            Trainer::Search if self.settings.search_n > 0 => {
                game.run_full_game(&IslandSearchTrainer::new(self.config.clone())?, &mut rng)?;
            }
            Trainer::Island | Trainer::Search => {
                game.run_full_game(&IslandTrainer::new(self.config.clone()), &mut rng)?;
            }
        }
        Run::finish(seed, &game, start.elapsed(), search_stats)
    }

    fn measure<'a>(&self, deck: &'a Deck) -> Result<Profile<'a>> {
        let workers = self.settings.threads;
        let runs = thread::scope(|scope| -> Result<Vec<Run>> {
            let mut handles = Vec::new();
            for worker in 0..workers {
                let handle = thread::Builder::new().spawn_scoped(scope, move || -> Result<Vec<Run>> {
                    let mut batch = Vec::new();
                    for offset in (worker..self.settings.runs as usize).step_by(workers) {
                        let seed = self.settings.seed + offset as u64;
                        let run = self
                            .one(deck, seed)
                            .with_context(|| format!("{} 种子 {seed}", deck.profile))?;
                        batch.push(run);
                    }
                    Ok(batch)
                })?;
                handles.push(handle);
            }
            let mut runs = Vec::new();
            for handle in handles {
                runs.extend(handle.join().map_err(|_| anyhow!("评测线程异常结束"))??);
            }
            Ok(runs)
        })?;
        Profile::new(deck, runs)
    }
}

/// 单一档位的日服初始局面和生效配置，装配过程与整局评测相同。
pub(super) struct Fixture {
    pub(super) deck: Deck,
    pub(super) game: IslandGame,
    pub(super) config: IslandConfig,
}

impl Fixture {
    pub(super) fn load(root: &Path, profile: &str, search_n: Option<usize>) -> Result<Self> {
        ensure!(profile != "all", "诊断命令一次只能选择一个档位");
        let options = Options {
            profile: profile.into(),
            trainer: Trainer::Search,
            search_n,
            darc: Some(false),
            ..Options::default()
        };
        let experiment = Experiment::load(root, &options)?;
        let deck = options.selected_decks(root)?.pop().context("缺少指定档位")?;
        Ok(Self {
            game: experiment.game(&deck)?,
            deck,
            config: experiment.config,
        })
    }
}

#[derive(Serialize)]
struct Report<'a> {
    settings: Settings,
    profiles: Vec<Profile<'a>>,
}

pub(super) fn run(root: &Path, args: &[String]) -> Result<()> {
    Options::parse(args)?.execute(root)
}

impl Options {
    fn execute(self, root: &Path) -> Result<()> {
        let experiment = Experiment::load(root, &self)?;
        let decks = self.selected_decks(root)?;
        let profiles = decks
            .iter()
            .map(|deck| experiment.measure(deck))
            .collect::<Result<_>>()?;
        let report = Report {
            settings: experiment.settings,
            profiles,
        };
        let out = self.out.as_deref();
        write_report(out, &report)?;
        if out.is_some() {
            for profile in report.profiles {
                profile.print()?;
            }
        }
        Ok(())
    }
}

pub(super) fn write_report(out: Option<&Path>, report: &impl Serialize) -> Result<()> {
    let json = serde_json::to_string_pretty(report)?;
    if let Some(path) = out {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, json).with_context(|| format!("写入 {} 失败", path.display()))?;
    } else {
        println!("{json}");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
