//! 小黑板会话只保留最近一份通过校验的计算。展示和运气结算仍以当前帧为准。

use std::sync::Arc;

use anyhow::Result;
use island_core::value::EventRoot;
use island_core::{Action, IslandConfig, IslandGame};

use super::{Failure, FrameOutput, FrameStats, Preview, Selection};

pub(super) enum SearchRoot {
    Board(Box<IslandGame>, Vec<Action>),
    Event(Arc<EventRoot>),
}

impl SearchRoot {
    fn same_search(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Board(a, left), Self::Board(b, right)) => a == b && left == right,
            (Self::Event(a), Self::Event(b)) => a.same_search(b),
            _ => false,
        }
    }
}

struct Completed {
    game_id: u64,
    config: IslandConfig,
    seed: u64,
    root: SearchRoot,
    pick: Selection,
    // 未通过帧复核时不算已展示。等价更新仍可使用刚算完的样本。
    published: bool,
}

impl Completed {
    fn matches(&self, game_id: u64, config: &IslandConfig, seed: u64, root: &SearchRoot) -> bool {
        self.game_id == game_id && self.seed == seed && self.config == *config && self.root.same_search(root)
    }
}

#[derive(Default)]
pub(crate) struct RecentDecision {
    last: Option<Completed>,
    #[cfg(test)]
    searches: usize,
}

impl RecentDecision {
    pub(crate) fn clear(&mut self) {
        self.last = None;
    }

    // 旧观测失效时不再沿用其展示结果。尚未发布的新计算仍须等待最新帧核验。
    pub(crate) fn discard_published(&mut self) {
        if self.last.as_ref().is_some_and(|last| last.published) {
            self.clear();
        }
    }

    pub(super) fn shown(&self, game_id: u64, config: &IslandConfig, seed: u64, root: &SearchRoot) -> bool {
        self.last
            .as_ref()
            .is_some_and(|last| last.published && last.matches(game_id, config, seed, root))
    }

    pub(crate) fn confirm(&mut self, frame: &mut FrameOutput) {
        let Some(last) = &mut self.last else {
            return;
        };
        if last.published {
            frame.stats = FrameStats::Repeat;
        }
        last.published = true;
    }

    #[cfg(test)]
    pub(crate) fn search_count(&self) -> usize {
        self.searches
    }
}

pub(super) struct Online<'a> {
    pub(super) game_id: u64,
    recent: &'a mut RecentDecision,
    ready: &'a mut dyn FnMut(Preview<'_>) -> Result<()>,
}

impl<'a> Online<'a> {
    pub(super) fn new(
        game_id: u64,
        recent: &'a mut RecentDecision,
        ready: &'a mut dyn FnMut(Preview<'_>) -> Result<()>,
    ) -> Self {
        Self { game_id, recent, ready }
    }

    pub(super) fn select(
        self,
        root: SearchRoot,
        config: &IslandConfig,
        seed: u64,
        mut preview: Preview<'_>,
        choose: impl FnOnce() -> Result<Selection, Failure>,
    ) -> Result<Selection, Failure> {
        let searching = match &mut preview {
            Preview::Board { searching, .. } | Preview::Event { searching, .. } => searching,
        };
        if let Some(last) = &self.recent.last
            && last.matches(self.game_id, config, seed, &root)
        {
            if !last.published {
                *searching = false;
                (self.ready)(preview)?;
            }
            return Ok(Selection {
                reused: true,
                ..last.pick.clone()
            });
        }
        self.recent.clear();
        let searching = *searching;
        (self.ready)(preview)?;
        #[cfg(test)]
        if searching {
            self.recent.searches += 1;
        }
        let pick = choose()?;
        // 搜索失败后临时给出的基策不阻止下一帧重试。
        if !searching || pick.source == "search" {
            self.recent.last = Some(Completed {
                game_id: self.game_id,
                config: config.clone(),
                seed,
                root,
                pick: pick.clone(),
                published: false,
            });
        }
        Ok(pick)
    }
}
