//! 赛历、目标分支与区间义务。报名时锁定可参赛的节目。

use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use umasim::game::{BaseGame, Uma};

mod calendar;
mod goals;
mod online;

use super::schedule::{Schedule, island_day};
use super::{Action, IslandGame, Stage};
pub use calendar::RaceProgram;
use goals::{Deadline, Target};
pub use online::{GoalInput, HomeInput, RaceInput};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::test_race_panel;

/// 两次继承等事件结算后的实际适性。数值 1 至 8，依次对应 G 至 S。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aptitudes {
    /// 草地、泥地。
    pub ground: [u8; 2],
    /// 短距离、英里、中距离、长距离。
    pub distance: [u8; 4],
    /// 逃、先行、差、追。
    pub style: [u8; 4],
}

impl Aptitudes {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.ground
                .iter()
                .chain(&self.distance)
                .chain(&self.style)
                .all(|n| (1..=8).contains(n)),
            "适性档位必须在 1 至 8 之间"
        );
        Ok(())
    }
}

/// 单场比赛的实际目标结果。自选赛的区间条件在当日所有事件后另行检查。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RaceGoal {
    /// 固定目标或 URA 达成。
    Met,
    /// 自选赛，没有单场固定目标。
    NotRequired,
}

/// 已经入账的单场记录。日期从 1 开始，粉丝为累计估计值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RaceRecord {
    /// 游戏回合。
    pub day: u8,
    /// 比赛节目的主表编号。
    pub program_id: u32,
    /// 主表原始比赛等级，G1、G2、G3 分别为 100、200、300。
    pub grade: u16,
    /// 最终名次。
    pub rank: u16,
    /// 比赛及赛后首笔事件结束时的粉丝总数。在线历史未提供总数时记零。
    pub fans: u32,
    /// 本次实际发放的发展 Pt。在线历史未提供该项时记零。
    pub development: u16,
    /// 该场目标的实际结果。
    pub goal: RaceGoal,
}

/// 已确定的育成失败原因。失败后保留终止面板。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CareerFailure {
    /// 已确认无法报名当天的固定目标。
    NotEntered,
    /// 粉丝目标未达成。
    Fans,
    /// 指定等级及名次的场数不足。
    Placements,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Branch {
    Target(u32),
    NoTarget,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Today {
    branch: Option<Branch>,
    offered: Option<Vec<u32>>,
    grade: Option<u8>,
}

#[derive(Clone, Copy)]
struct PlacementGoal {
    grade: u16,
    max_rank: u16,
}

impl PlacementGoal {
    fn counts(self, grade: u16, rank: u16) -> bool {
        grade <= self.grade && (self.max_rank == 0 || rank <= self.max_rank)
    }
}

struct RaceProgress {
    goal: PlacementGoal,
    need: u16,
    left: u16,
    today: Option<&'static RaceProgram>,
}

impl RaceProgress {
    fn required(&self) -> bool {
        self.today.is_some() && self.need >= self.left
    }
}

/// 同一决策点的赛程与自选节目。只有拟报节目能满足本段目标时才携带场次占比。
#[derive(Clone, Copy)]
pub(super) struct RaceDay {
    pub(super) timing: Schedule,
    optional: Option<&'static RaceProgram>,
    obligation_fraction: f64,
}

impl RaceDay {
    fn new(timing: Schedule) -> Self {
        Self {
            timing,
            optional: None,
            obligation_fraction: 0.0,
        }
    }
}

/// 当前实际报名节目的赛后收益，供动作估值读取。
pub(crate) struct RacePreview {
    /// 当天入账的发展 Pt。
    pub(crate) development: u16,
    /// 按预计名次和卡组加成折算的新增粉丝。
    pub(crate) fans: u32,
    /// 自选赛的奖励档位。
    pub(crate) tier: Option<u8>,
    /// 赛后属性和技能 Pt 共用的倍率。
    pub(crate) scale: f64,
    /// 本场能推进限期目标时，剩余需求占可赛日的比例，最高为 1。
    pub(crate) obligation_fraction: f64,
}

/// 本次报名的赛程和节目。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) schedule: Schedule,
    pub(super) program: RaceProgram,
    pub(super) rank: u16,
    pub(super) fans: u32,
    placed_fans: u32,
}

impl Entry {
    pub(super) fn prize_scale(self, race_bonus: i32) -> f64 {
        (100.0 + f64::from(race_bonus)) * f64::from(self.placed_fans) / (100.0 * f64::from(self.program.base_fans))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Races {
    today: Today,
    // 始终保留原表。适性变化及实际报名都可能改写底座上当时可用的最高档。
    original_grades: Arc<Vec<i32>>,
    minimum: Option<u8>,
    aptitudes: Option<Aptitudes>,
    branches: std::collections::BTreeMap<u8, Branch>,
    history: Vec<RaceRecord>,
    failure: Option<CareerFailure>,
}

impl Races {
    /// 新局按 B 以上的场地和距离适性筛选自选赛。
    pub(super) fn new_career(grades: Arc<Vec<i32>>) -> Result<Self> {
        ensure!(
            grades.len() >= umaai_core::race_grades::RACE_TABLE_LEN && grades.iter().all(|n| (0..=4).contains(n)),
            "自选赛等级表须至少 72 项且各项为 0 至 4"
        );
        Ok(Self {
            original_grades: grades,
            minimum: Some(crate::config::DEFAULT_MIN_RACE_APTITUDE),
            ..Self::default()
        })
    }

    fn set_aptitudes(&mut self, aptitudes: Aptitudes) -> Result<()> {
        aptitudes.validate()?;
        self.aptitudes = Some(aptitudes);
        Ok(())
    }

    pub(super) fn next_day(&mut self) {
        self.today = Today::default();
    }

    fn counted(&self, start: u32, end: u32, goal: PlacementGoal) -> usize {
        self.history
            .iter()
            .filter(|r| (start..=end).contains(&(u32::from(r.day) - 1)) && goal.counts(r.grade, r.rank))
            .count()
    }

    fn check_deadline(&mut self, day: u8, taiwan: bool, base: &BaseGame, fans: Option<u32>) -> Result<()> {
        let Some(goal) = goals::deadline(taiwan, base.uma.uma_id, day)? else {
            return Ok(());
        };
        let failure = match goal {
            Deadline::Fans(required) => fans.is_some_and(|n| n < required).then_some(CareerFailure::Fans),
            Deadline::Races { grade, max_rank, count } => {
                let span = base.uma.find_free_race(base.turn).context("限期比赛缺少起止日期")?;
                ensure!(span.end_turn + 1 == u32::from(day), "限期日期与主表不符");
                let n = self.counted(span.start_turn, span.end_turn, PlacementGoal { grade, max_rank });
                (n < usize::from(count)).then_some(CareerFailure::Placements)
            }
            // 特殊条件没有数值判据，前向模拟暂按通过处理。
            Deadline::Special => None,
        };
        if self.failure.is_none() {
            self.failure = failure;
        }
        Ok(())
    }
}

impl IslandGame {
    /// 读取本局已登记的适性。没有实际记录时返回空值。
    pub fn observed_aptitudes(&self) -> Option<Aptitudes> {
        self.races.aptitudes
    }

    /// 按当前服别读取赛事的等级、场地、距离、人数和最低粉丝数。此查询不代表实际获准报名。
    pub fn program(&self, id: u32) -> Result<RaceProgram> {
        calendar::program(self.taiwan_training, id)
    }

    /// 按游戏回合升序查询已结算的比赛。
    pub fn race_history(&self) -> &[RaceRecord] {
        &self.races.history
    }

    /// 查询上一笔实际赛果。尚未结算时不把参赛记成胜利。
    pub fn last_race(&self) -> Option<&RaceRecord> {
        self.races.history.last()
    }

    /// 返回导致育成提前终止的目标失败原因。
    pub fn career_failure(&self) -> Option<CareerFailure> {
        self.races.failure
    }

    /// 是否因无法报名或限期未达成而提前终止育成。
    pub fn career_failed(&self) -> bool {
        self.career_failure().is_some()
    }

    fn race_context(&self, day: u8) -> Result<()> {
        ensure!(self.career_failure().is_none(), "育成已结束");
        ensure!(
            self.stage == Stage::Train && self.day()? == day,
            "当前不是 T{day} 的报名阶段"
        );
        ensure!(self.progress()?.awaiting_action(day), "T{day} 已经行动");
        Ok(())
    }

    pub(super) fn check_region_change(&self) -> Result<()> {
        ensure!(
            self.stage != Stage::End
                && self.races.history.is_empty()
                && self.races.branches.is_empty()
                && self.races.today == Today::default()
                && self.career_failure().is_none(),
            "已经登记比赛或分支，不能切换服别"
        );
        goals::targets(true, self.base.uma.uma_id, self.day()?)?;
        Ok(())
    }

    /// 读取本服当前衣装的场地及距离适性。有实际观测时优先使用观测。
    pub fn race_aptitudes(&self) -> Result<([u8; 2], [u8; 4])> {
        if let Some(actual) = self.observed_aptitudes() {
            Ok((actual.ground, actual.distance))
        } else {
            calendar::aptitudes(self.taiwan_training, self.base.uma.uma_id)
        }
    }

    /// 更新当前适性，并同步刷新已设置的自选赛等级表和限期掩码。
    pub fn set_race_aptitudes(&mut self, aptitudes: Aptitudes) -> Result<()> {
        self.races.set_aptitudes(aptitudes)?;
        self.update_race_filter()
    }

    /// 按指定的最低适性筛选自选赛。阈值由调用者给出，1 至 8 依次对应 G 至 S。
    ///
    /// 更新等级表时同步更新限期的可报日期。后续继承若改变适性，会重新计算。
    pub fn set_race_filter(&mut self, day: u8, minimum: u8) -> Result<()> {
        self.race_context(day)?;
        ensure!(self.races.minimum.is_some(), "通用帧缺少离线赛历等级表");
        self.configure_race_filter(minimum)
    }

    pub(super) fn configure_race_filter(&mut self, minimum: u8) -> Result<()> {
        ensure!((1..=8).contains(&minimum), "自选赛适性门槛必须为 1 至 8");
        if self.races.minimum.is_some_and(|old| old != minimum) {
            self.apply_race_filter(minimum)?;
            self.races.minimum = Some(minimum);
        }
        Ok(())
    }

    fn apply_race_filter(&mut self, minimum: u8) -> Result<()> {
        let (ground, distance) = self.race_aptitudes()?;
        let grades = calendar::filtered_grades(
            self.taiwan_training,
            ground,
            distance,
            minimum,
            &self.races.original_grades,
        )?;
        let mut spans = self.base.uma.free_races.clone();
        for span in &mut spans {
            span.update_turn_mask(&grades)?;
        }
        self.base.race_grades = Arc::new(grades);
        self.base.uma.free_races = spans;
        Ok(())
    }

    pub(super) fn update_race_filter(&mut self) -> Result<()> {
        if let Some(minimum) = self.races.minimum {
            self.apply_race_filter(minimum)?;
        }
        Ok(())
    }

    /// 当前回合若涉及目标分支，返回可选的比赛编号。
    pub fn target_branches(&self) -> Result<Vec<u32>> {
        let targets = self.race_targets(self.day()?)?;
        if !targets.iter().any(|t| t.determine_race != 0) {
            return Ok(Vec::new());
        }
        Ok(targets.iter().map(|t| t.program).collect())
    }

    /// 在分支日登记实际目标。传空表示该分支当天没有固定比赛。
    pub fn set_target_branch(&mut self, day: u8, program: Option<u32>) -> Result<()> {
        self.race_context(day)?;
        let targets = self.target_branches()?;
        ensure!(!targets.is_empty(), "当前没有待定的目标赛分支");
        let selected = if let Some(program) = program {
            ensure!(targets.contains(&program), "不属于本日目标分支");
            Branch::Target(program)
        } else {
            Branch::NoTarget
        };
        ensure!(
            self.races.today.branch.is_none_or(|old| old == selected),
            "当日目标分支冲突"
        );
        self.races
            .check_branch(self.taiwan_training, self.base.uma.uma_id, day, selected)?;
        self.races.branches.insert(day, selected);
        self.races.today.branch = Some(selected);
        Ok(())
    }
}

impl Races {
    // 历史和当日的分支都受同一目标序号约束，不能跨日重复达成。
    fn check_branch(&self, taiwan: bool, uma: u32, day: u8, selected: Branch) -> Result<()> {
        if let Some(grade) = self.today.grade {
            let Branch::Target(id) = selected else {
                bail!("已登记目标等级，不能跳过目标");
            };
            ensure!(
                calendar::program(taiwan, id)?.tier() == Some(grade),
                "目标分支与等级不符"
            );
        }
        let candidates = goals::targets(taiwan, uma, day)?;
        let target = candidates.first().context("当前没有目标分支")?;
        let mut alternatives = std::collections::BTreeSet::new();
        let mut played = false;
        let mut last = day;
        for t in 1..=72 {
            for other in goals::targets(taiwan, uma, t)?
                .iter()
                .filter(|r| r.order == target.order)
            {
                alternatives.insert((t, other.determine_race, other.flag));
                last = last.max(t);
                if t < day && matches!(self.branches.get(&t), Some(Branch::Target(_))) {
                    played = true;
                }
            }
        }
        ensure!(!played || selected == Branch::NoTarget, "同一目标已经选择过其他日期");
        if alternatives.len() > 1 && day == last && !played {
            ensure!(selected != Branch::NoTarget, "本日须明确选择一个实际目标赛");
        }
        Ok(())
    }
}

impl IslandGame {
    /// 自选赛的实际可报清单。只对本回合有效，传空列表会关闭自选赛。
    ///
    /// 日历只列候选。已知服务器报名限制时，应在读取候选前提供本接口的输入。
    pub fn set_race_entries(&mut self, day: u8, ids: &[u32]) -> Result<()> {
        self.race_context(day)?;
        let mut ordered = ids.to_vec();
        ordered.sort_unstable();
        ensure!(ordered.windows(2).all(|pair| pair[0] != pair[1]), "可报清单有重复比赛");
        for &id in &ordered {
            let program = calendar::program(self.taiwan_training, id)?;
            ensure!(program.eligible_day(day), "比赛 {id} 不属于 T{day} 的自选赛历");
        }
        self.races.today.offered = Some(ordered);
        Ok(())
    }

    fn race_targets(&self, day: u8) -> Result<&'static [Target]> {
        goals::targets(self.taiwan_training, self.base.uma.uma_id, day)
    }

    pub(super) fn target_today(&self, day: u8) -> Result<bool> {
        self.goal_on(day, day)
    }

    /// 按已登记分支及默认选择，判断当前日至 T78 的一基游戏回合是否安排目标赛或 URA。
    /// 只读取目标赛历与本局已知分支，不预测实际报名资格或赛果。
    pub(crate) fn projected_goal_race(&self, turn: usize) -> Result<bool> {
        let today = self.day()?;
        let day = u8::try_from(turn)?;
        ensure!((today..=78).contains(&day), "目标赛预览日期 T{day} 越界");
        self.goal_on(today, day)
    }

    fn race_development(&self, day: u8, schedule: Schedule) -> Result<u16> {
        if !(3..=60).contains(&day) {
            return Ok(0);
        }
        let bonus = self.bonuses()?.and_then(|b| b.development()).unwrap_or(0);
        let extra = if schedule == Schedule::Target {
            200
        } else {
            self.data.effects(&self.built()?, 101, 0)?.race_percent
        };
        Ok(((100 + i32::from(bonus) + extra) / 5).try_into()?)
    }

    /// 预判下次可进行岛训练的日期和此前必赛的发展 Pt。连续比赛只在副本上累计赛果和粉丝。
    pub(super) fn forced_development_before_training(&self, end: u8) -> Result<(u32, Option<u8>)> {
        let mut total = 0;
        let mut projection = None;
        for day in self.day()? + 1..=end {
            let target = self.projected_goal_race(usize::from(day))?;
            let required = if target {
                None
            } else {
                let state = projection.as_ref().unwrap_or(self);
                state.race_options()?.required_program(day)?
            };
            if !target && required.is_none() {
                if island_day(day) {
                    return Ok((total, Some(day)));
                }
                continue;
            }
            let future = projection.get_or_insert_with(|| self.clone());
            future.base.turn = i32::from(day) - 1;
            future.home = None;
            future.races.next_day();
            let entry = if let Some(program) = required {
                future.project_entry(Schedule::Required, *program)?
            } else {
                let Some(program) = future.eligible_target(day)? else {
                    return Ok((total, None));
                };
                future.project_entry(Schedule::Target, program)?
            };
            let record = future.race_record(day, entry)?;
            total += u32::from(record.development);
            future.record_race(record)?;
        }
        Ok((total, None))
    }

    fn goal_on(&self, today: u8, day: u8) -> Result<bool> {
        self.races
            .goal_on(self.taiwan_training, self.base.uma.uma_id, today, day)
    }
}

impl Races {
    // 条件目标默认选择第一个发生的日期，同一序号已参赛时不再重复。
    fn goal_on(&self, taiwan: bool, uma: u32, today: u8, day: u8) -> Result<bool> {
        if let Some(branch) = self.branches.get(&day) {
            return Ok(matches!(branch, Branch::Target(_)));
        }
        let Some(target) = goals::targets(taiwan, uma, day)?.first() else {
            return Ok(false);
        };
        if target.determine_race != 0 {
            let same_goal = |prior| -> Result<bool> {
                Ok(goals::targets(taiwan, uma, prior)?
                    .iter()
                    .any(|t| t.order == target.order))
            };
            for (&prior, branch) in &self.branches {
                if prior < day && matches!(branch, Branch::Target(_)) && same_goal(prior)? {
                    return Ok(false);
                }
            }
            // 尚未决定的同序号目标默认占用最早日期。仅今天能有已知的跳过决定。
            for prior in today..day {
                if prior == today && self.today.branch == Some(Branch::NoTarget) {
                    continue;
                }
                if same_goal(prior)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

impl IslandGame {
    /// 至下一场固定目标赛的粉丝缺口，兼顾沿途限期。同日多场取最低门槛，未知粉丝不计缺口。
    pub(crate) fn fan_shortfall(&self) -> Result<u32> {
        let Some(fans) = self.fans else {
            return Ok(0);
        };
        let required = goals::fan_requirement(self.taiwan_training, self.base.uma.uma_id, self.day()?, |id| {
            Ok(self.program(id)?.need_fans)
        })?;
        Ok(required.saturating_sub(fans))
    }

    fn race_options(&self) -> Result<RaceOptions<'_>> {
        let (ground, distance) = self.race_aptitudes()?;
        Ok(RaceOptions {
            uma: &self.base.uma,
            races: &self.races,
            taiwan: self.taiwan_training,
            fans: self.fans,
            enabled: self.race_command_enabled(),
            today: self.day()?,
            minimum: self.races.minimum.context("缺少自选赛适性门槛")?,
            ground,
            distance,
        })
    }

    /// 按适性、已知粉丝和可选的报名清单筛选当日自选赛。必赛时仅列出预计达标的节目。
    pub fn optional_races(&self) -> Result<Vec<RaceProgram>> {
        self.race_context(self.day()?)?;
        self.race_options()?.list()
    }

    pub(super) fn race_schedule(&self, day: u8) -> Result<RaceDay> {
        // 不含剧本状态的引擎帧仅能列出底座候选，不能按此续跑或写入赛果。
        if self.construction.is_none() {
            return Ok(RaceDay::new(Schedule::current(&self.base)?));
        }
        if self.target_today(day)? {
            return Ok(RaceDay::new(if day > 72 { Schedule::Final } else { Schedule::Target }));
        }
        if !self.race_command_enabled() || !self.base.can_self_race() {
            return Ok(RaceDay::new(Schedule::None));
        }
        self.race_options()?.schedule()
    }
}

// 一次决策内的报名条件。适性随局面更新，不能沿用到下一回合。
struct RaceOptions<'a> {
    uma: &'a Uma,
    races: &'a Races,
    taiwan: bool,
    fans: Option<u32>,
    enabled: bool,
    today: u8,
    minimum: u8,
    ground: [u8; 2],
    distance: [u8; 4],
}

impl RaceOptions<'_> {
    // 每天按原始档位与当前适性取交集。未知粉丝不设门槛，主页限制只对观测日有效。
    fn programs(
        &self,
        day: u8,
        goal: Option<PlacementGoal>,
    ) -> Result<impl Iterator<Item = &'static RaceProgram> + '_> {
        let current = day == self.today;
        let enabled = (14..=72).contains(&day) && (!current || self.enabled);
        let uma = self.uma.uma_id;
        let (programs, ceiling) = if enabled && !self.races.goal_on(self.taiwan, uma, self.today, day)? {
            let grades = &self.races.original_grades;
            let ceiling = *grades.get(usize::from(day - 1)).context("自选赛日期越界")?;
            (calendar::optional(self.taiwan, day)?, ceiling)
        } else {
            (&[][..], 0)
        };
        let offered = self.races.today.offered.as_deref().filter(|_| current);
        let (ground, distance, min) = (self.ground, self.distance, self.minimum);
        Ok(programs.iter().filter(move |program| {
            self.fans.is_none_or(|fans| fans >= program.need_fans)
                && offered.is_none_or(|list| list.binary_search(&program.id).is_ok())
                && program.permitted_tier(ground, distance, min, ceiling).is_some()
                && goal.is_none_or(|g| g.counts(program.grade, program.placement(ground, distance).0))
        }))
    }

    // 从指定日到本段截止日，每天最多计一次。只按当前已知粉丝计算，赛果入账后重新查询。
    fn progress(&self, day: u8) -> Result<Option<RaceProgress>> {
        let Some(span) = self.uma.find_free_race(i32::from(day) - 1) else {
            return Ok(None);
        };
        let end = u8::try_from(span.end_turn + 1)?;
        let Some(Deadline::Races { grade, max_rank, count }) = goals::deadline(self.taiwan, self.uma.uma_id, end)?
        else {
            return Ok(None);
        };
        let goal = PlacementGoal { grade, max_rank };
        let completed = self.races.counted(span.start_turn, span.end_turn, goal);
        let need = count.saturating_sub(u16::try_from(completed)?);
        if need == 0 {
            return Ok(None);
        }
        let mut today = None;
        let mut left = 0;
        for later in day..=end {
            if !span.mask.contains_turn(i32::from(later) - 1) {
                continue;
            }
            let mut candidates = self.programs(later, Some(goal))?;
            if later == day {
                today = candidates.min_by_key(|p| (p.grade, p.id));
                left += u16::from(today.is_some());
            } else if candidates.next().is_some() {
                left += 1;
            }
        }
        Ok(Some(RaceProgress { goal, need, left, today }))
    }

    fn required_program(&self, day: u8) -> Result<Option<&'static RaceProgram>> {
        Ok(self.progress(day)?.filter(RaceProgress::required).and_then(|p| p.today))
    }

    fn list(&self) -> Result<Vec<RaceProgram>> {
        let required = self.progress(self.today)?.filter(RaceProgress::required);
        Ok(self.programs(self.today, required.map(|p| p.goal))?.copied().collect())
    }

    fn schedule(&self) -> Result<RaceDay> {
        if let Some(progress) = self.progress(self.today)?
            && progress.today.is_some()
        {
            return Ok(RaceDay {
                timing: if progress.required() {
                    Schedule::Required
                } else {
                    Schedule::Optional
                },
                optional: progress.today,
                obligation_fraction: f64::from(progress.need.min(progress.left)) / f64::from(progress.left),
            });
        }
        let Some(program) = self.programs(self.today, None)?.min_by_key(|p| (p.grade, p.id)) else {
            return Ok(RaceDay::new(Schedule::None));
        };
        Ok(RaceDay {
            optional: Some(program),
            ..RaceDay::new(Schedule::Optional)
        })
    }
}

impl IslandGame {
    /// 当日固定目标赛的候选编号与所需最高名次。名次为零表示仅要求出赛。
    pub fn target_programs(&self) -> Result<Vec<(u32, u16)>> {
        let day = self.day()?;
        self.race_context(day)?;
        Ok(self.target_candidates(day)?.collect())
    }

    fn target_candidates(&self, day: u8) -> Result<impl Iterator<Item = (u32, u16)>> {
        let targets = self.race_targets(day)?;
        let targets = if self.target_today(day)? { targets } else { &[] };
        Ok(targets
            .iter()
            .filter(|t| self.races.today.branch.is_none_or(|v| v == Branch::Target(t.program)))
            .map(|t| (t.program, t.max_rank)))
    }

    /// 为当日的多档目标赛指定报名等级。
    pub fn set_target_race_grade(&mut self, day: u8, grade: u8) -> Result<()> {
        self.race_context(day)?;
        ensure!((1..=4).contains(&grade), "目标赛等级必须为 1 至 4");
        let mut tiers = Vec::new();
        for target in self.race_targets(day)? {
            if let Some(tier) = self.program(target.program)?.tier() {
                tiers.push(tier);
            }
        }
        tiers.sort_unstable();
        tiers.dedup();
        ensure!(tiers.len() > 1 && tiers.contains(&grade), "目标赛不涉及该等级分支");
        ensure!(
            self.races.today.grade.is_none_or(|old| old == grade),
            "已知目标等级冲突"
        );
        if let Some(branch) = self.races.today.branch {
            let Branch::Target(id) = branch else {
                bail!("当前分支没有目标赛");
            };
            ensure!(self.program(id)?.tier() == Some(grade), "已选目标分支等级不符");
        }
        self.races.today.grade = Some(grade);
        Ok(())
    }

    fn target_entry(&self) -> Result<Option<RaceProgram>> {
        let day = self.day()?;
        self.race_context(day)?;
        self.eligible_target(day)
    }

    fn eligible_target(&self, day: u8) -> Result<Option<RaceProgram>> {
        for (id, _) in self.target_candidates(day)? {
            let program = self.program(id)?;
            if self.races.today.grade.is_none_or(|g| program.tier() == Some(g))
                && self.fans.is_none_or(|fans| fans >= program.need_fans)
            {
                return Ok(Some(program));
            }
        }
        Ok(None)
    }

    pub(super) fn has_enough_fans(&self) -> Result<bool> {
        Ok(!self.target_today(self.day()?)? || self.target_entry()?.is_some())
    }

    /// 登记已知的目标赛未能报名且育成结束。仅接受目标赛主页禁用比赛或确认粉丝不足的局面。
    pub fn record_missed_target(&mut self, day: u8) -> Result<()> {
        self.race_context(day)?;
        ensure!(self.target_candidates(day)?.next().is_some(), "当前不是固定目标赛");
        ensure!(
            !self.race_command_enabled() || !self.has_enough_fans()?,
            "未确认本场目标无法报名"
        );
        self.races.failure = Some(CareerFailure::NotEntered);
        Ok(())
    }

    pub(super) fn prepare_entry(&self, day: u8, action: &Action) -> Result<Entry> {
        self.entry_for_schedule(self.race_schedule(day)?, action)
    }

    /// 按已准入的赛程和实际报名节目预览赛后收益及场次占比。
    pub(super) fn preview_entry(&self, day: RaceDay, action: &Action) -> Result<RacePreview> {
        let entry = self.entry_for_schedule(day, action)?;
        Ok(RacePreview {
            development: self.race_development(self.day()?, entry.schedule)?,
            fans: entry.fans,
            tier: entry.program.tier(),
            scale: entry.prize_scale(self.base.uma.race_bonus),
            obligation_fraction: day.obligation_fraction,
        })
    }

    fn entry_for_schedule(&self, day: RaceDay, action: &Action) -> Result<Entry> {
        let program = match (day.timing, action) {
            (Schedule::Target, Action::TargetRace) | (Schedule::Final, Action::FinalRace) => {
                self.target_entry()?.context("目标赛未达到参赛要求")?
            }
            (Schedule::Required | Schedule::Optional, Action::Race) => {
                self.race_context(self.day()?)?;
                *day.optional.context("本回合没有可报名的自选赛")?
            }
            _ => bail!("比赛类别与当日目标不符"),
        };
        self.project_entry(day.timing, program)
    }

    /// 将指定回合视为独立单帧，按本服当日目标和实际适性估算新增粉丝。回合从 1 开始。
    ///
    /// 遵循已知目标分支，不推断未观测的前序分支是否已占用同一目标。
    /// 不校验当日参赛条件，不读取实际赛果，返回值不能作为允许报名的依据。
    pub fn race_fans_preview(&self, turn: u8, program_id: u32) -> Result<u32> {
        let program = self.program(program_id)?;
        // 单帧校验未观察其他日期的选择。只排除已知跳过、已完成或与指定分支冲突的目标。
        let target = self.race_targets(turn)?.iter().any(|t| t.program == program_id)
            && self.goal_on(turn, turn)?
            && self
                .races
                .branches
                .get(&turn)
                .is_none_or(|b| *b == Branch::Target(program_id))
            && (turn != self.day()? || self.races.today.grade.is_none_or(|grade| program.tier() == Some(grade)));
        let schedule = if target { Schedule::Target } else { Schedule::Optional };
        Ok(self.project_entry(schedule, program)?.fans)
    }

    fn project_entry(&self, schedule: Schedule, program: RaceProgram) -> Result<Entry> {
        let (rank, placed_fans) = if matches!(schedule, Schedule::Optional | Schedule::Required) {
            let (ground, distance) = self.race_aptitudes()?;
            program.placement(ground, distance)
        } else {
            (1, program.base_fans)
        };
        let bonus = u64::from(self.deck_fan_bonus());
        let fans = u64::from(placed_fans) * (100 + bonus) * 105 / 10_000;
        Ok(Entry {
            schedule,
            program,
            rank,
            fans: fans.try_into()?,
            placed_fans,
        })
    }

    /// 在应用任何赛后奖励前校验累计粉丝和发展 Pt。赛程预判和实际结算共用同一份记录。
    pub(super) fn race_record(&self, day: u8, entry: Entry) -> Result<RaceRecord> {
        let development = self.race_development(day, entry.schedule)?;
        let fans = self
            .fans
            .unwrap_or_default()
            .checked_add(entry.fans)
            .context("粉丝总数溢出")?;
        let optional = matches!(entry.schedule, Schedule::Required | Schedule::Optional);
        Ok(RaceRecord {
            day,
            program_id: entry.program.id,
            grade: entry.program.grade,
            rank: entry.rank,
            fans,
            development,
            goal: if optional { RaceGoal::NotRequired } else { RaceGoal::Met },
        })
    }

    pub(super) fn record_race(&mut self, record: RaceRecord) -> Result<()> {
        if record.goal == RaceGoal::Met && self.race_targets(record.day)?.iter().any(|t| t.determine_race != 0) {
            self.races
                .branches
                .insert(record.day, Branch::Target(record.program_id));
        }
        self.fans = Some(record.fans);
        self.races.history.push(record);
        Ok(())
    }

    pub(super) fn check_race_deadline(&mut self, day: u8) -> Result<()> {
        self.races
            .check_deadline(day, self.taiwan_training, &self.base, self.fans)
    }
}
