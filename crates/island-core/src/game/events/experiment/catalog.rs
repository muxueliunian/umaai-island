//! 主表控制候选及连锁上限。可确认效果和缺少效果的剧情占用相同的抽取机会。

use std::collections::BTreeSet;
use std::num::{NonZeroU8, NonZeroU32};
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;

use super::super::{EventProgress, EventSource};
use super::{EventChoice, EventEffects, KnownEvent, Pick};
use umasim::game::{BasePerson, Uma};

const LOTTERY: u32 = 501029302;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    NewYear,
    Fixed,
    Conditional,
    Uma,
    Chain,
    Support,
    Guest,
    Tucker,
    MoodLoss,
    ExtraTraining,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog {
    pub(super) uma: u32,
    pub(super) deck: [u32; 6],
    chain_limits: [u8; 6],
    stories: Vec<Story>,
    missing: Vec<Story>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Story {
    pub(super) story: u32,
    pub(super) kind: Kind,
    card: Option<u32>,
    day: Option<u8>,
    timing: u8,
    #[serde(default)]
    options: Vec<Vec<Outcome>>,
    #[serde(skip)]
    slot: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Outcome {
    stats: [i32; 6],
    vital: i32,
    max_vital: i32,
    motivation: i32,
    bond: i32,
    hints: Vec<(u32, u8, u8)>,
    add_flags: Vec<u32>,
    unsupported: bool,
    #[serde(default)]
    missing_bond: bool,
}

impl Catalog {
    pub(super) fn get() -> Result<&'static Self> {
        static DATA: LazyLock<Result<Catalog>> =
            LazyLock::new(|| Catalog::load(include_str!("../../../../../../data/experiment_stories.json")));
        DATA.as_ref().map_err(|e| anyhow!("实验剧情表无效 {e:#}"))
    }

    fn load(json: &str) -> Result<Self> {
        let mut catalog: Self = serde_json::from_str(json)?;
        ensure!(
            catalog.uma == 102902 && catalog.deck == [302604, 300624, 302634, 300194, 300440, 302574],
            "实验仅覆盖台服 102902 六卡"
        );
        ensure!(
            catalog
                .stories
                .iter()
                .all(|s| !s.options.is_empty() && s.options.iter().all(|o| !o.is_empty()))
                && catalog.missing.iter().all(|s| s.options.is_empty()),
            "剧情选项与缺口清单冲突"
        );
        catalog.stories.append(&mut catalog.missing);
        // 排序不依赖某段是否已有奖励数据。补齐空缺不会改变同种子的剧情索引。
        catalog.stories.sort_by_key(|s| s.story);
        let mut ids = BTreeSet::new();
        let mut lengths = [0u8; 6];
        for story in &mut catalog.stories {
            let id = story.story;
            ensure!(ids.insert(id), "实验剧情 {id} 重复");
            story.check_timing()?;
            story.slot = story
                .card
                .and_then(|card| catalog.deck.iter().position(|v| v / 10 == card));
            match story.kind {
                Kind::Chain => {
                    let slot = story.slot.context("连锁不属于实验卡组")?;
                    let (series, step) = story.chain()?;
                    ensure!(
                        series.get() == 800000001 + (catalog.deck[slot] / 10) * 1000
                            && lengths[slot].checked_add(1) == Some(step.get()),
                        "卡槽 {slot} 连锁断档"
                    );
                    lengths[slot] = step.get();
                }
                Kind::Support | Kind::Tucker => ensure!(story.slot.is_some(), "缺少编组内卡槽"),
                Kind::Guest => ensure!(story.card.is_some() && story.slot.is_none(), "来宾与卡组冲突"),
                Kind::Fixed | Kind::NewYear => {
                    ensure!(story.day.is_some_and(|d| (1..=78).contains(&d)), "固定剧情缺少时点")
                }
                _ => ensure!(story.card.is_none(), "非支援剧情不能带卡号"),
            }
        }
        ensure!(lengths == catalog.chain_limits, "卡片连锁与主表段数不符");
        ensure!(
            catalog.find(LOTTERY)?.timing == 6 && catalog.find(LOTTERY)?.day == Some(49),
            "抽签时点"
        );
        for day in [25, 49] {
            ensure!(catalog.new_year(day)?.options.len() == 3, "T{day} 新年选项有误");
        }
        Ok(catalog)
    }

    pub(super) fn find(&self, id: u32) -> Result<&Story> {
        self.stories
            .iter()
            .find(|s| s.story == id)
            .with_context(|| format!("未知实验剧情 {id}"))
    }

    pub(super) fn new_year(&self, day: u8) -> Result<&Story> {
        self.stories
            .iter()
            .find(|s| s.kind == Kind::NewYear && s.day == Some(day))
            .with_context(|| format!("T{day} 新年剧情缺失"))
    }

    pub(super) fn at(&self, day: u8, timing: u8) -> impl Iterator<Item = &Story> {
        self.stories
            .iter()
            .filter(move |s| (s.kind == Kind::Fixed || s.story == LOTTERY) && s.day == Some(day) && s.timing == timing)
    }

    pub(super) fn eligible(&self, progress: &EventProgress, kind: Kind) -> Result<Vec<&Story>> {
        let mut pool = Vec::new();
        for story in &self.stories {
            if story.kind == kind {
                let chain = (kind == Kind::Chain).then(|| story.chain()).transpose()?;
                if progress.eligible_story(story.story, story.slot, chain) {
                    pool.push(story);
                }
            }
        }
        Ok(pool)
    }
}

impl Story {
    fn check_timing(&self) -> Result<()> {
        let valid = match self.kind {
            Kind::NewYear => self.timing == 1 && matches!(self.day, Some(25 | 49)),
            Kind::Fixed => matches!(self.timing, 1 | 3),
            Kind::Conditional => matches!(self.timing, 1 | 3 | 6),
            Kind::ExtraTraining => self.timing == 6 && self.day.is_none() && self.story == super::EXTRA,
            _ => self.timing == 1 && self.day.is_none(),
        };
        ensure!(valid, "剧情 {} 时点与类别不符", self.story);
        Ok(())
    }

    pub(super) fn modeled(&self) -> bool {
        self.kind != Kind::Conditional || self.story == LOTTERY
    }

    fn chain(&self) -> Result<(NonZeroU32, NonZeroU8)> {
        let step = self.story % 1000;
        Ok((
            NonZeroU32::new(self.story - step + 1).context("连锁编号")?,
            NonZeroU8::new(step.try_into()?).context("连锁段数")?,
        ))
    }

    pub(super) fn choose(&self, pick: Option<Pick>) -> Result<(Option<EventChoice>, &Outcome)> {
        let id = self.story;
        if id == LOTTERY {
            ensure!(
                pick.and_then(|p| p.result) == Some(NonZeroU8::MIN),
                "T49 抽签只能显式选择已观察到的回复情景 result=1"
            );
        }
        let total =
            NonZeroU8::new(self.options.len().try_into()?).with_context(|| format!("剧情 {id} 缺少可靠的奖励模板"))?;
        let selected = match pick {
            Some(p) => p.option,
            None if total.get() == 1 => NonZeroU8::MIN,
            None => bail!("剧情 {id} 需要指定 1 至 {total} 中的选项"),
        };
        let options = self
            .options
            .get(usize::from(selected.get() - 1))
            .with_context(|| format!("剧情 {id} 选项越界"))?;
        let which = match pick.and_then(|p| p.result) {
            Some(r) => usize::from(r.get() - 1),
            None if options.len() == 1 => 0,
            None => bail!(
                "剧情 {id} 选项 {selected} 有 {} 个候选，缺少 result，不能假定概率",
                options.len()
            ),
        };
        let result = options.get(which).with_context(|| format!("剧情 {id} 候选结果越界"))?;
        ensure!(!result.unsupported, "剧情 {id} 的选中分支缺少可靠效果");
        Ok(((total.get() > 1).then_some(EventChoice { selected, total }), result))
    }

    fn source(&self) -> Result<EventSource> {
        let slot = || self.slot.context("缺少编组内剧情槽位");
        let card = || self.card.context("缺少剧情卡号");
        Ok(match self.kind {
            Kind::Chain => {
                let (series, step) = self.chain()?;
                EventSource::Chain {
                    slot: slot()?,
                    card: card()?,
                    series,
                    step,
                }
            }
            Kind::Guest => EventSource::Guest { card: card()? },
            Kind::Tucker | Kind::Support => EventSource::Support { slot: slot()?, card: card()? },
            Kind::MoodLoss => EventSource::MoodLoss,
            Kind::Fixed | Kind::Uma => EventSource::Uma,
            Kind::Conditional if self.story == LOTTERY => EventSource::Uma,
            _ => bail!("剧情 {} 没有已确认的触发方式", self.story),
        })
    }

    pub(super) fn event(&self, uma: &Uma, persons: &[BasePerson], pick: Option<Pick>) -> Result<KnownEvent> {
        let (choice, outcome) = self.choose(pick)?;
        if self.story == LOTTERY {
            // 仅有一次干劲已满、状态为幸运体质的抽签净增量，无法确定低干劲时的变化。
            let observed = umaai_core::UmaFlags {
                lucky_count: 1,
                ..Default::default()
            };
            ensure!(
                uma.motivation == 5 && uma.flags == observed,
                "T49 抽签仅核实满干劲且只有一次幸运体质的情景"
            );
            ensure!(outcome.vital == 20, "T49 抽签的实包回复不符");
        }
        Ok(KnownEvent {
            story: self.story,
            source: self.source()?,
            choice,
            max_times: Some(NonZeroU8::MIN),
            exclusive_group: None,
            effects: outcome.effects(uma, persons, self.slot)?,
        })
    }
}

impl Outcome {
    pub(super) fn effects(&self, uma: &Uma, persons: &[BasePerson], slot: Option<usize>) -> Result<EventEffects> {
        let mut effects = EventEffects {
            stats: self.stats,
            vital: self.vital,
            max_vital: self.max_vital,
            hints: self.hints.clone(),
            ..Default::default()
        };
        super::apply_mood(uma, &mut effects, self.motivation);
        if self.bond != 0 || self.missing_bond {
            let slot = slot.context("非编组卡缺少牵绊对象")?;
            let current = persons.get(slot).context("剧情牵绊槽位越界")?.friendship;
            if self.missing_bond {
                ensure!(current == 100, "槽位 {slot} 牵绊未满，缺少该剧情的基础牵绊值");
            } else {
                let bonus = if self.bond > 0 && uma.flags.aijiao { 2 } else { 0 };
                let value = self.bond.checked_add(bonus).context("剧情牵绊增量溢出")?;
                effects.bonds.push((slot, value.clamp(-current, 100 - current)));
            }
        }
        for id in &self.add_flags {
            let flags = effects.flags.get_or_insert_with(|| uma.flags.clone());
            match id {
                7 => flags.qiezhe = true,
                8 => flags.aijiao = true,
                _ => bail!("剧情状态 {id} 尚未核实"),
            }
        }
        Ok(effects)
    }
}
