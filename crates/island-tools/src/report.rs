//! 官方评分的整局汇总和配对差。比较只使用档位定义和原始记录。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use island_core::IslandGame;
use island_core::search::SearchTotals;
use serde::{Deserialize, Serialize};
use umaai_core::Data;
use umasim::game::Game;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Deck {
    pub profile: String,
    pub uma_id: u32,
    pub cards: [u32; 6],
}

pub(super) fn validate_deck(uma_id: u32, cards: [u32; 6]) -> Result<()> {
    let data = Data::get()?;
    data.get_uma(uma_id)?;
    let mut characters = BTreeSet::from([uma_id / 100]);
    for id in cards {
        let card = data.get_card(id / 10)?;
        let rank = (id % 10) as usize;
        ensure!(rank <= 4 && rank < card.card_value.len(), "卡号 {id} 突破档无效");
        ensure!(characters.insert(card.chara_id), "卡号 {id} 角色冲突");
    }
    Ok(())
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Run {
    seed: u64,
    official_score: i32,
    skill_pt: i32,
    five_status: [i32; 5],
    // 新评测始终保留本局原始上限。比较旧记录时允许缺失，不据此重算分数。
    five_status_limit: Option<[i32; 5]>,
    cap_hits: [bool; 5],
    career_failed: bool,
    periods_passed: u8,
    elapsed_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    search_stats: Option<Box<SearchTotals>>,
}

impl Run {
    pub(super) fn finish(
        seed: u64,
        game: &IslandGame,
        elapsed: Duration,
        search_stats: Option<SearchTotals>,
    ) -> Result<Self> {
        let uma = game.uma();
        let reachable = game.reachable_status_limits();
        let cap_hits = std::array::from_fn(|i| uma.five_status[i] >= reachable[i]);
        Ok(Self {
            seed,
            official_score: uma.calc_score()?,
            skill_pt: uma.skill_pt,
            five_status: uma.five_status,
            five_status_limit: Some(uma.five_status_limit),
            cap_hits,
            career_failed: game.career_failed(),
            periods_passed: game.view().great_reviews,
            elapsed_ms: elapsed.as_secs_f64() * 1000.0,
            search_stats: search_stats.map(Box::new),
        })
    }
}

#[derive(Serialize)]
pub(super) struct Profile<'a> {
    #[serde(flatten)]
    deck: &'a Deck,
    runs: Vec<Run>,
    summary: Summary,
}

impl<'a> Profile<'a> {
    pub(super) fn new(deck: &'a Deck, mut runs: Vec<Run>) -> Result<Self> {
        validate_runs(&deck.profile, &mut runs)?;
        let summary = Summary::of(&runs)?;
        Ok(Self { deck, runs, summary })
    }

    pub(super) fn print(&self) -> Result<()> {
        println!("{} {}", self.deck.profile, serde_json::to_string(&self.summary)?);
        Ok(())
    }
}

fn validate_runs(profile: &str, runs: &mut [Run]) -> Result<()> {
    ensure!(
        !profile.trim().is_empty() && !runs.is_empty(),
        "档位名或局数为空 {profile}"
    );
    runs.sort_unstable_by_key(|r| r.seed);
    let mut previous = None;
    for r in runs {
        ensure!(previous != Some(r.seed), "{profile} 重复种子 {}", r.seed);
        ensure!(r.periods_passed <= 5, "{profile} 达标期数越界");
        ensure!(r.elapsed_ms.is_finite() && r.elapsed_ms >= 0.0, "{profile} 耗时无效");
        previous = Some(r.seed);
    }
    Ok(())
}

#[derive(Serialize)]
struct Summary {
    mean: f64,
    se: Option<f64>,
    p50: f64,
    p90: f64,
    five_status_mean: [f64; 5],
    cap_hit_rate: [f64; 5],
    skill_pt_mean: f64,
    period_pass_rate: f64,
    failure_rate: f64,
    elapsed_ms_mean: f64,
}

impl Summary {
    fn of(runs: &[Run]) -> Result<Self> {
        let mut scores: Vec<_> = runs.iter().map(|r| f64::from(r.official_score)).collect();
        let (mean, se) = estimate(&scores)?;
        scores.sort_unstable_by(f64::total_cmp);
        let quantile = |p: f64| {
            let index = (scores.len() - 1) as f64 * p;
            let lo = scores[index.floor() as usize];
            lo + (scores[index.ceil() as usize] - lo) * index.fract()
        };
        let n = runs.len() as f64;
        let five_status_mean =
            std::array::from_fn(|i| runs.iter().map(|r| f64::from(r.five_status[i])).sum::<f64>() / n);
        let cap_hit_rate = std::array::from_fn(|i| runs.iter().filter(|r| r.cap_hits[i]).count() as f64 / n);
        let elapsed_ms_mean = runs.iter().map(|r| r.elapsed_ms).sum::<f64>() / n;
        ensure!(elapsed_ms_mean.is_finite(), "平均耗时溢出");
        Ok(Self {
            mean,
            se,
            p50: quantile(0.5),
            p90: quantile(0.9),
            five_status_mean,
            cap_hit_rate,
            skill_pt_mean: runs.iter().map(|r| f64::from(r.skill_pt)).sum::<f64>() / n,
            period_pass_rate: runs.iter().map(|r| f64::from(r.periods_passed)).sum::<f64>() / (5.0 * n),
            failure_rate: runs.iter().filter(|r| r.career_failed).count() as f64 / n,
            elapsed_ms_mean,
        })
    }
}

fn estimate(values: &[f64]) -> Result<(f64, Option<f64>)> {
    ensure!(!values.is_empty(), "没有评分样本");
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let se = (values.len() > 1).then(|| {
        let squares = values.iter().map(|x| (x - mean).powi(2)).sum::<f64>();
        (squares / (n * (n - 1.0))).sqrt()
    });
    ensure!(mean.is_finite() && se.is_none_or(f64::is_finite), "评分统计溢出");
    Ok((mean, se))
}

#[derive(Deserialize)]
struct Sample {
    profile: String,
    uma_id: u32,
    cards: [u32; 6],
    runs: Vec<Run>,
}

#[derive(Deserialize)]
struct Samples {
    profiles: Vec<Sample>,
}

impl Samples {
    fn read(path: &str) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("读取 {path} 失败"))?;
        serde_json::from_slice(&bytes).with_context(|| format!("解析 {path} 失败"))
    }

    fn ordered(mut self) -> Result<Vec<Sample>> {
        ensure!(!self.profiles.is_empty(), "缺少评测档位");
        let mut names = BTreeSet::new();
        for profile in &mut self.profiles {
            let name = &profile.profile;
            ensure!(names.insert(name.as_str()), "重复档位 {name}");
            validate_runs(name, &mut profile.runs)?;
        }
        self.profiles.sort_unstable_by(|a, b| a.profile.cmp(&b.profile));
        Ok(self.profiles)
    }
}

#[derive(Debug, Serialize)]
struct Comparison {
    pairs: usize,
    delta: f64,
    se: Option<f64>,
    z: Option<f64>,
    wins: usize,
    ties: usize,
    losses: usize,
    failure_rate_delta: f64,
}

fn paired(base: Samples, candidate: Samples, common_seeds: bool) -> Result<BTreeMap<String, Comparison>> {
    let base = base.ordered().context("基准无效")?;
    let candidate = candidate.ordered().context("候选无效")?;
    ensure!(base.len() == candidate.len(), "两侧档位数不一致");
    for (a, b) in base.iter().zip(&candidate) {
        let name = &a.profile;
        ensure!(name == &b.profile, "档位不匹配 {name} 与 {}", b.profile);
        ensure!(a.uma_id == b.uma_id && a.cards == b.cards, "{name} 马娘或卡组不匹配");
    }
    let mut results = BTreeMap::new();
    for (a, b) in base.into_iter().zip(candidate) {
        let name = a.profile;
        if !common_seeds {
            ensure!(a.runs.len() == b.runs.len(), "{name} 两侧局数不一致");
        }
        let mut differences = Vec::with_capacity(a.runs.len().min(b.runs.len()));
        let mut failures = 0_i64;
        // 两侧已按种子排序。只在全量校验后才允许跳过未配对记录。
        let mut right = b.runs.iter().peekable();
        for x in a.runs {
            if common_seeds {
                while right.next_if(|y| y.seed < x.seed).is_some() {}
                if right.peek().is_none_or(|y| y.seed != x.seed) {
                    continue;
                }
            }
            let y = right.next().context("候选缺少配对记录")?;
            ensure!(x.seed == y.seed, "{name} 种子不匹配 {} 与 {}", x.seed, y.seed);
            differences.push(f64::from(y.official_score) - f64::from(x.official_score));
            failures += i64::from(y.career_failed) - i64::from(x.career_failed);
        }
        let pairs = differences.len();
        ensure!(pairs > 0, "{name} 没有共同种子");
        let (delta, se) = estimate(&differences)?;
        let z = se.filter(|s| *s > 0.0).map(|s| delta / s);
        ensure!(z.is_none_or(f64::is_finite), "{name} z 溢出");
        let wins = differences.iter().filter(|&&v| v > 0.0).count();
        let losses = differences.iter().filter(|&&v| v < 0.0).count();
        results.insert(
            name,
            Comparison {
                pairs,
                delta,
                se,
                z,
                wins,
                ties: pairs - wins - losses,
                losses,
                failure_rate_delta: failures as f64 / pairs as f64,
            },
        );
    }
    Ok(results)
}

fn compare_args(args: &[String]) -> Result<(&str, &str, bool)> {
    let mut common_seeds = false;
    let mut paths = Vec::new();
    for arg in args {
        if arg == "--common-seeds" {
            ensure!(!common_seeds, "重复参数 {arg}");
            common_seeds = true;
        } else {
            ensure!(!arg.starts_with("--") && !arg.is_empty(), "无效参数 {arg}");
            paths.push(arg.as_str());
        }
    }
    let [base, candidate] = paths.as_slice() else {
        bail!("用法：compare [--common-seeds] <基准.json> <候选.json>");
    };
    Ok((base, candidate, common_seeds))
}

/// 按档位和种子比较两份基准，默认严格配对，指定 `--common-seeds` 时仅统计每档交集。
pub(super) fn compare(args: &[String]) -> Result<()> {
    let (base, candidate, common_seeds) = compare_args(args)?;
    let results = paired(Samples::read(base)?, Samples::read(candidate)?, common_seeds)?;
    println!("{}", serde_json::to_string_pretty(&results)?);
    Ok(())
}

#[cfg(test)]
mod tests;
