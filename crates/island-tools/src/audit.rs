//! 实录复算只使用行动前观测。各局独立建局，各服独立汇总。

mod frame;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use island_core::{IslandData, IslandGame};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use umaai::Config;
use umaai_core::Data;
use umasim::game::InheritInfo;

use self::frame::{Frame, Stats};
use crate::report::validate_deck;

#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Server {
    Jp,
    Tw,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Capture {
    server: Server,
    scenario_id: u32,
    uma_id: u32,
    cards: [u32; 6],
    #[serde(default, deserialize_with = "optional")]
    card_levels: Option<[u8; 6]>,
    inherit: InheritInfo,
    turns: Vec<Frame>,
}

// 可选键允许省略，显式提供时必须是完整值，不能为 null。
fn optional<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

// Serde 的结构体默认也接受位置数组，单元枚举也可用外部标签对象表示。
// 保留针对原文的强类型解析以拒绝重复键，再核对实录要求的 JSON 形状。
fn check_objects(value: &Value) -> Result<()> {
    for (key, field) in value.as_object().context("实录记录必须为对象")? {
        if field.is_null() {
            continue;
        }
        match key.as_str() {
            "server" => ensure!(field.is_string(), "server 必须为字符串"),
            "turns" | "panels" | "seats" => {
                for (index, item) in field.as_array().context("记录列表必须为数组")?.iter().enumerate() {
                    check_objects(item).with_context(|| format!("{key}[{index}]"))?;
                }
            }
            "inherit" | "before" | "after" | "construction" | "context" | "race_result" | "tucker_event"
            | "rest_outcome" => check_objects(field).with_context(|| key.clone())?,
            _ => {}
        }
    }
    Ok(())
}

struct Audit {
    data: Arc<IslandData>,
    grades: Vec<i32>,
    servers: BTreeMap<Server, Stats>,
}

impl Audit {
    fn load(root: &Path) -> Result<Self> {
        let dir = root.join("data");
        Data::init(&dir)?;
        let config = Config::load_from_data_root(&dir, None)?;
        Ok(Self {
            data: Arc::new(IslandData::load(&dir)?),
            grades: config.race_grades()?.to_vec(),
            servers: BTreeMap::new(),
        })
    }

    fn capture(&mut self, text: &str) -> Result<()> {
        let case: Capture = serde_json::from_str(text)?;
        check_objects(&serde_json::from_str(text)?)?;
        ensure!(case.scenario_id == self.data.scenario_id, "剧本编号不符");
        ensure!(!case.turns.is_empty(), "缺少行动日");
        validate_deck(case.uma_id, case.cards)?;
        // 开局要把蓝因子乘七并加到初始属性上，先拦截不合法的外部输入。
        ensure!(
            case.inherit.blue_count.iter().all(|&v| (0..=i32::MAX / 8).contains(&v))
                && case.inherit.extra_count.iter().all(|&v| v >= 0),
            "继承数值越界"
        );
        let mut game = IslandGame::newgame(case.uma_id, &case.cards, case.inherit, &self.grades, self.data.clone())?;
        if case.server == Server::Tw {
            game.use_taiwan_training()?;
        }
        if let Some(levels) = case.card_levels {
            game.set_card_levels(levels).context("card_levels")?;
        }
        let stats = self.servers.entry(case.server).or_default();
        let mut previous = 0;
        for frame in case.turns {
            let turn = frame.turn;
            ensure!(turn > previous && turn <= 78, "T{turn} 回合越界或未严格递增");
            let observation = frame.predict(&game, &self.data).with_context(|| format!("T{turn}"))?;
            stats.observe(observation);
            previous = turn;
        }
        Ok(())
    }

    fn read(&mut self, path: &Path, text: &str) -> Result<()> {
        let text = text.trim_start_matches('\u{feff}');
        ensure!(!text.trim().is_empty(), "实录文件为空");
        match extension(path).as_str() {
            "json" => self.capture(text),
            "jsonl" => {
                for (line, entry) in text.lines().enumerate() {
                    if !entry.trim().is_empty() {
                        self.capture(entry).with_context(|| format!("第 {} 行", line + 1))?;
                    }
                }
                Ok(())
            }
            _ => bail!("请输入 .json 或 .jsonl 文件"),
        }
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn collect(path: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            collect(&path, files)?;
        } else if kind.is_file() && matches!(extension(&path).as_str(), "json" | "jsonl") {
            files.push(path);
        }
    }
    Ok(())
}

fn inspect(root: &Path, input: &Path) -> Result<BTreeMap<Server, Stats>> {
    let mut files = Vec::new();
    if input.is_dir() {
        collect(input, &mut files).with_context(|| format!("读取目录 {} 失败", input.display()))?;
        ensure!(!files.is_empty(), "目录 {} 没有实录文件", input.display());
        files.sort();
    } else {
        files.push(input.to_owned());
    }
    let mut audit = Audit::load(root)?;
    for file in files {
        let text = fs::read_to_string(&file).with_context(|| format!("读取 {} 失败", file.display()))?;
        audit
            .read(&file, &text)
            .with_context(|| format!("实录 {}", file.display()))?;
    }
    Ok(audit.servers)
}

pub(super) fn run(root: &Path, args: &[String]) -> Result<()> {
    let [flag, input] = args else {
        bail!("用法：audit-capture --input <文件或目录>");
    };
    ensure!(flag == "--input" && !input.is_empty(), "需要 --input <文件或目录>");
    let report = inspect(root, Path::new(input))?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

#[cfg(test)]
mod tests;
