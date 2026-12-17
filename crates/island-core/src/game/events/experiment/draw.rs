//! 普通剧情机会按台服实验配置抽一次。组内才根据剩余候选重新分配权重。

use anyhow::{Context, Result, ensure};
use rand::Rng;
use rand::distr::Distribution;
use rand::distr::weighted::WeightedIndex;
use rand::seq::IndexedRandom;
use umaai_core::Data;

use super::super::EventProgress;
use super::{Catalog, Kind, Story};

const SUPPORT: [(Kind, u32); 4] = [
    (Kind::Chain, 21),
    (Kind::Support, 6),
    (Kind::Tucker, 2),
    (Kind::Guest, 5),
];

impl Catalog {
    fn support<'a>(&'a self, progress: &EventProgress, rng: &mut impl Rng) -> Result<Option<&'a Story>> {
        let mut weights = [0u32; 4];
        let mut choices = Vec::new();
        for (index, (kind, weight)) in SUPPORT.into_iter().enumerate() {
            let pool = self.eligible(progress, kind)?;
            if !pool.is_empty() {
                weights[index] = weight;
            }
            choices.push(pool);
        }
        if weights == [0; 4] {
            return Ok(None);
        }
        let selected = WeightedIndex::new(weights)?.sample(rng);
        let pool = choices.get(selected).context("支援来源抽取越界")?;
        Ok(Some(*pool.choose(rng).context("已抽中的支援来源没有候选")?))
    }

    pub(super) fn draw(&self, day: u8, progress: &EventProgress, rng: &mut impl Rng) -> Result<Option<&Story>> {
        let data = Data::get()?;
        ensure!((1..=78).contains(&day), "普通事件回合越界");
        if data.consts.no_event_turns.contains(&(i32::from(day) - 1)) {
            return Ok(None);
        }
        let weights = data.consts.get_event_distribution();
        ensure!(weights.iter().all(|p| (0.0..=1.0).contains(p)), "普通事件概率无效");
        let group = WeightedIndex::new(weights)?.sample(rng);
        match group {
            0 => self.support(progress, rng),
            1 => Ok(self.eligible(progress, Kind::Uma)?.choose(rng).copied()),
            2 => Ok(self.eligible(progress, Kind::MoodLoss)?.choose(rng).copied()),
            _ => Ok(None),
        }
    }
}
