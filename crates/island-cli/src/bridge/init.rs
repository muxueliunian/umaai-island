//! 初始化进程私有的静态数据和 Rayon 工作线程。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use island_core::{IslandConfig, IslandData, SCENARIO_ID};
use rayon::{ThreadPool, ThreadPoolBuilder};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use umaai::Config;
use umaai_core::Data;

use super::Failure;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Init {
    protocol_version: u32,
    region: String,
    scenario_id: u32,
    data_root: Option<PathBuf>,
    threads: Option<usize>,
}

pub(crate) struct Engine {
    pub(super) data: Arc<IslandData>,
    pub(super) base: Config,
    pub(super) config: IslandConfig,
    pub(super) pool: ThreadPool,
}

impl Engine {
    pub(super) fn load(init: Init) -> Result<(Self, Value), Failure> {
        if init.protocol_version != 1 || init.region != "tw" || init.scenario_id != SCENARIO_ID {
            return Err(Failure::invalid("仅支持 protocol_version=1、region=tw、scenario_id=11"));
        }
        if init.threads.is_some_and(|n| n == 0 || n > rayon::max_num_threads()) {
            return Err(Failure::invalid("threads 超出可用范围"));
        }
        Self::open(init).map_err(|e| Failure::invalid(format!("初始化失败，{e:#}")))
    }

    fn open(init: Init) -> Result<(Self, Value)> {
        let root = match init.data_root {
            Some(path) => {
                ensure!(path.is_absolute(), "data_root 必须为绝对路径");
                path
            }
            None => {
                let exe = std::env::current_exe()?;
                let dir = exe.parent().context("无法定位可执行程序目录")?;
                [dir.join("data"), dir.join("../../data")]
                    .into_iter()
                    .find(|path| path.join("island.json").is_file())
                    .context("缺少 data_root，程序旁和仓根均无数据目录")?
            }
        };
        let root = root.canonicalize()?;
        let digest = asset_digest(&root)?;
        let engine = Self::from_root(&root, init.threads)?;
        let response = json!({
            "protocol_version": 1, "region": "tw", "scenario_id": SCENARIO_ID,
            "engine_version": env!("CARGO_PKG_VERSION"), "data_digest": digest,
            "capabilities": {
                "taiwan_training": true, "actual_card_levels": true, "no_tucker": true,
                "panel_verify": true, "plan_stage": true
            }
        });
        Ok((engine, response))
    }

    pub(crate) fn online(root: &Path, seed: Option<u64>, search_n: Option<usize>) -> Result<Self> {
        let mut engine = Self::from_root(&root.canonicalize()?, None)?;
        if let Some(n) = search_n {
            ensure!(n <= 4096, "搜索预算不能超过 4096");
            engine.config.search.search_n = n;
        }
        if let Some(seed) = seed {
            engine.base.sim.seed = seed;
        }
        Ok(engine)
    }

    fn from_root(root: &Path, threads: Option<usize>) -> Result<Self> {
        let data = Arc::new(IslandData::load(root)?);
        let base = Config::load_from_data_root(root, None)?;
        let mut config = IslandConfig::load(root.join("island_config.toml"), None)?;
        // 两个实局入口均不向搜索注入跨帧历史。小黑板单独按实选做配对复评。
        config.search.darc_enabled = false;
        let mut pool = ThreadPoolBuilder::new();
        if let Some(threads) = threads {
            pool = pool.num_threads(threads);
        }
        let pool = pool.build()?;
        // 全局数据只在其他可失败的初始化工作完成后安装。
        Data::init(root)?;
        Ok(Self { data, base, config, pool })
    }
}

// v1 握手明确要求数据摘要。只包含实际读取的资产，内嵌表以本二进制编译时的字节为准。
fn asset_digest(root: &Path) -> Result<String> {
    let mut digest = Sha256::new();
    let mut absorb = |name: &str, bytes: &[u8]| {
        digest.update(name.as_bytes());
        digest.update([0]);
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    };
    for file in [
        "manifest.json",
        "umaDB.json",
        "cardDB.json",
        "text_data_dict.json",
        "events.json",
        "constants.json",
        "island.json",
        "ai_config.toml",
        "island_config.toml",
    ] {
        let bytes = std::fs::read(root.join(file)).with_context(|| format!("读取 {file}"))?;
        absorb(file, &bytes);
    }
    absorb(
        "card_effects.json",
        include_bytes!("../../../../data/card_effects.json"),
    );
    absorb("hints.json", include_bytes!("../../../../data/hints.json"));
    absorb(
        "race_calendar.json",
        include_bytes!("../../../../data/race_calendar.json"),
    );
    absorb("race_goals.json", include_bytes!("../../../../data/race_goals.json"));
    absorb("tw_routes.json", include_bytes!("../../../../data/tw_routes.json"));
    absorb("tw_friend.json", include_bytes!("../../../../data/tw_friend.json"));
    Ok(format!("{:x}", digest.finalize()))
}
