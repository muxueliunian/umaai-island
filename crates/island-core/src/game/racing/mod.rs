//! 已知赛事、报名范围和限期状态。最高可报等级不代表实际参加的比赛。

use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use umasim::game::base::BaseGame;

mod calendar;
mod goals;

use super::schedule::Schedule;
use super::{Action, IslandGame, Stage};
pub use calendar::RaceProgram;
use goals::{Deadline, Target};

#[cfg(test)]
mod tests;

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
    pub(in crate::game) fn validate(&self) -> Result<()> {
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
    /// 未达成且已确定育成结束。重试中的中间名次不能作为最终结果。
    Failed,
    /// 自选赛，没有单场固定目标。
    NotRequired,
}

/// 已经入账的单场记录。日期从 1 开始，成绩和粉丝均为实结。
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
    /// 比赛及赛后首笔事件结束时的粉丝总数。
    pub fans: u32,
    /// 本次实际发放的发展 Pt。
    pub development: u16,
    /// 该场目标的实际结果。
    pub goal: RaceGoal,
}

/// 已确定的育成失败原因。失败后保留终止面板。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CareerFailure {
    /// 单场目标赛或 URA 未达到所需名次。
    Target,
    /// 已确认无法报名当天的固定目标。
    NotEntered,
    /// 粉丝目标未达成。
    Fans,
    /// 指定等级及名次的场数不足。
    Placements,
    /// 特殊限期由实录确认未通过。
    Special,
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
    special: Option<bool>,
    post_fans: Option<u32>,
    grade: Option<u8>,
}

/// 本次选择的参赛类别。保存实际报名时已知的粉丝，等到收到赛果才记成绩。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) schedule: Schedule,
    pub(super) fans: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Races {
    today: Today,
    minimum: Option<u8>,
    aptitudes: Option<Aptitudes>,
    branches: std::collections::BTreeMap<u8, Branch>,
    history: Vec<RaceRecord>,
    failure: Option<CareerFailure>,
}

impl Races {
    pub(super) fn observed(&self) -> Option<Aptitudes> {
        self.aptitudes
    }

    pub(super) fn set_aptitudes(&mut self, aptitudes: Aptitudes) -> Result<()> {
        aptitudes.validate()?;
        self.aptitudes = Some(aptitudes);
        Ok(())
    }

    pub(super) fn next_day(&mut self) {
        self.today = Today::default();
    }

    fn target_today(&self, targets: &[Target], day: u8) -> Result<bool> {
        if targets.iter().any(|t| t.determine_race != 0) {
            let branch = self
                .today
                .branch
                .with_context(|| format!("T{day} 缺少目标赛分支，请明确当日目标"))?;
            Ok(matches!(branch, Branch::Target(_)))
        } else {
            Ok(!targets.is_empty())
        }
    }

    fn target<'a>(&self, targets: &'a [Target], program: u32) -> Result<&'a Target> {
        if let Some(branch) = self.today.branch {
            ensure!(branch == Branch::Target(program), "实际比赛与已选目标分支不符");
        }
        targets
            .iter()
            .find(|t| t.program == program)
            .context("实际比赛不在当日目标中")
    }

    fn counted(&self, start: u32, end: u32, grade: u16, max_rank: u16) -> usize {
        self.history
            .iter()
            .filter(|r| {
                (start..=end).contains(&(u32::from(r.day) - 1))
                    && r.grade <= grade
                    && (max_rank == 0 || r.rank <= max_rank)
            })
            .count()
    }

    fn check_deadline(&mut self, day: u8, base: &BaseGame, goal: Deadline, fans: Option<u32>) -> Result<()> {
        let failure = match goal {
            Deadline::Fans(required) => {
                let actual = fans.with_context(|| format!("T{day} 缺少限期粉丝总数"))?;
                (actual < required).then_some(CareerFailure::Fans)
            }
            Deadline::Races { grade, max_rank, count } => {
                let span = base.uma.find_free_race(base.turn).context("限期比赛缺少起止日期")?;
                ensure!(span.end_turn + 1 == u32::from(day), "限期日期与主表不符");
                let n = self.counted(span.start_turn, span.end_turn, grade, max_rank);
                (n < usize::from(count)).then_some(CareerFailure::Placements)
            }
            Deadline::Special => {
                let met = self.today.special.context("特殊限期缺少实录结果")?;
                (!met).then_some(CareerFailure::Special)
            }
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
        self.races.observed()
    }

    /// 按当前服别读取赛事的等级、场地、距离、人数和最低粉丝数。此查询不代表实际获准报名。
    pub fn program(&self, id: u32) -> Result<RaceProgram> {
        calendar::program(self.taiwan_training, id)
    }

    /// 已知赛后记录，按回合升序，包含未获胜但已结算的比赛。
    pub fn race_history(&self) -> &[RaceRecord] {
        &self.races.history
    }

    /// 查询上一笔实际赛果。尚未结算时不把参赛记成胜利。
    pub fn last_race(&self) -> Option<&RaceRecord> {
        self.races.history.last()
    }

    /// 返回已核实的目标失败原因。缺少输入时返回错误，不能据此判负。
    pub fn career_failure(&self) -> Option<CareerFailure> {
        self.races.failure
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

    /// 按指定的最低适性筛选自选赛。阈值由调用者给出，1 至 8 依次对应 G 至 S。
    ///
    /// 更新等级表时同步更新限期的可报日期。后续继承若改变适性，会重新计算。
    pub fn set_race_filter(&mut self, day: u8, minimum: u8) -> Result<()> {
        self.race_context(day)?;
        ensure!((1..=8).contains(&minimum), "自选赛适性门槛必须为 1 至 8");
        self.apply_race_filter(minimum)?;
        self.races.minimum = Some(minimum);
        Ok(())
    }

    fn apply_race_filter(&mut self, minimum: u8) -> Result<()> {
        let (ground, distance) = self.race_aptitudes()?;
        let grades = calendar::merged_grades(self.taiwan_training, ground, distance, minimum)?;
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

    /// 当前回合若涉及目标分支，返回可能的比赛编号。空列表表示不需要手动指定。
    pub fn target_branches(&self) -> Result<Vec<u32>> {
        let targets = self.race_targets(self.day()?)?;
        if !targets.iter().any(|t| t.determine_race != 0) {
            return Ok(Vec::new());
        }
        Ok(targets.iter().map(|t| t.program).collect())
    }

    /// 在分支日登记实际目标。传空表示该分支当天没有固定比赛。
    pub fn set_target_branch(&mut self, day: u8, program: Option<u32>) -> Result<()> {
        self.require_observed()?;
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
        self.check_branch(day, selected)?;
        self.races.branches.insert(day, selected);
        self.races.today.branch = Some(selected);
        Ok(())
    }

    fn check_branch(&self, day: u8, selected: Branch) -> Result<()> {
        if let Some(grade) = self.races.today.grade {
            let Branch::Target(id) = selected else {
                bail!("已登记目标等级，不能跳过目标");
            };
            ensure!(self.program(id)?.tier() == Some(grade), "目标分支与等级不符");
        }
        let candidates = self.race_targets(day)?;
        let target = candidates.first().context("当前没有目标分支")?;
        let mut alternatives = std::collections::BTreeSet::new();
        let mut played = false;
        let mut last = day;
        for t in 1..=72 {
            for other in self.race_targets(t)?.iter().filter(|r| r.order == target.order) {
                alternatives.insert((t, other.determine_race, other.flag));
                last = last.max(t);
                if t < day && matches!(self.races.branches.get(&t), Some(Branch::Target(_))) {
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

    /// 自选赛的实际可报清单。只对本回合有效，传空列表会关闭自选赛。
    ///
    /// 日历只列候选。已知服务器报名限制时，应在读取候选前提供本接口的输入。
    pub fn set_race_entries(&mut self, day: u8, ids: &[u32]) -> Result<()> {
        self.require_observed()?;
        self.race_context(day)?;
        let mut ordered = ids.to_vec();
        ordered.sort_unstable();
        ensure!(ordered.windows(2).all(|pair| pair[0] != pair[1]), "可报清单有重复比赛");
        for &id in &ordered {
            let program = calendar::program(self.taiwan_training, id)?;
            let maiden = self.maiden_pending() && program.maiden_day(day);
            ensure!(
                program.eligible_day(day) || maiden,
                "比赛 {id} 不属于 T{day} 的自选赛历"
            );
        }
        self.races.today.offered = Some(ordered);
        Ok(())
    }

    /// 登记在非比赛行动结束时已知的粉丝总数，供当前限期和后续支援卡使用。
    pub fn set_end_fan_count(&mut self, day: u8, fans: u32) -> Result<()> {
        self.ensure_end_input(day, false)?;
        ensure!(self.fans.is_none_or(|before| fans >= before), "结束粉丝不能低于行动前");
        self.races.today.post_fans = Some(fans);
        Ok(())
    }

    /// 提供无法从名次或粉丝条件推出的特殊限期实结。只接受该日未处理的 End。
    pub fn set_special_goal(&mut self, day: u8, met: bool) -> Result<()> {
        self.ensure_end_input(day, true)?;
        ensure!(
            matches!(self.deadline(day)?, Some(Deadline::Special)),
            "当前没有特殊限期"
        );
        self.races.today.special = Some(met);
        Ok(())
    }

    fn race_targets(&self, day: u8) -> Result<&'static [Target]> {
        goals::targets(self.taiwan_training, self.base.uma.uma_id, day)
    }

    // 仅供局前核对固定路线，含有条件分支或额外限期时不允许套用这套实验。
    pub(super) fn fixed_programs(&self, day: u8) -> Result<Vec<u32>> {
        let targets = self.race_targets(day)?;
        ensure!(
            self.deadline(day)?.is_none() && targets.iter().all(|t| t.determine_race == 0 && t.flag == 0),
            "T{day} 有额外限期或未核实的赛程分支"
        );
        Ok(targets.iter().map(|t| t.program).collect())
    }

    fn deadline(&self, day: u8) -> Result<Option<Deadline>> {
        goals::deadline(self.taiwan_training, self.base.uma.uma_id, day)
    }

    fn maiden_pending(&self) -> bool {
        self.races.history.iter().any(|race| race.day == 12) && !self.races.history.iter().any(|race| race.rank == 1)
    }

    fn calendar_open(&self) -> bool {
        self.base.can_self_race() || (self.maiden_pending() && self.races.today.offered.is_some())
    }

    fn permits(&self, program: &RaceProgram, day: u8, fans: Option<u32>) -> Result<bool> {
        let maiden = program.maiden_day(day) && self.maiden_pending() && self.races.today.offered.is_some();
        if !(program.eligible_day(day) || maiden) || fans.is_some_and(|n| n < program.need_fans) {
            return Ok(false);
        }
        if let Some(list) = &self.races.today.offered
            && list.binary_search(&program.id).is_err()
        {
            return Ok(false);
        }
        if let Some(minimum) = self.races.minimum {
            let (ground, distance) = self.race_aptitudes()?;
            let surface = ground.get(usize::from(program.ground)).context("场地越界")?;
            let length = distance.get(usize::from(program.distance)).context("距离越界")?;
            if *surface < minimum || *length < minimum {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 当前自选赛的日历候选，按适性、已知粉丝和实录可报清单筛选。未提供报名清单时不保证实机资格。
    pub fn optional_races(&self) -> Result<Vec<RaceProgram>> {
        let day = self.day()?;
        self.race_context(day)?;
        if !self.race_command_enabled()
            || !self.calendar_open()
            || self.races.target_today(self.race_targets(day)?, day)?
        {
            return Ok(Vec::new());
        }
        let required = self.required_grade(day)?;
        let mut result = Vec::new();
        for program in calendar::programs(self.taiwan_training)? {
            if required.is_none_or(|grade| program.grade <= grade) && self.permits(program, day, self.fans)? {
                result.push(*program);
            }
        }
        Ok(result)
    }

    fn required_grade(&self, day: u8) -> Result<Option<u16>> {
        let Some(span) = self.base.uma.find_free_race(self.base.turn) else {
            return Ok(None);
        };
        let deadline = u8::try_from(span.end_turn + 1)?;
        let Some(Deadline::Races { grade, max_rank, count }) = self.deadline(deadline)? else {
            return Ok(None);
        };
        let completed = self.races.counted(span.start_turn, span.end_turn, grade, max_rank);
        let needed = usize::from(count).saturating_sub(completed);
        if needed == 0 || !span.mask.contains_turn(self.base.turn) {
            return Ok(None);
        }
        let mut available = 0;
        for later in day + 1..=deadline {
            if !span.mask.contains_turn(i32::from(later) - 1) {
                continue;
            }
            // 未揭示的条件目标不视为已占用，也不向后读取比赛结果。
            let targets = self.race_targets(later)?;
            if targets.is_empty() || targets.iter().any(|t| t.determine_race != 0) {
                available += 1;
            }
        }
        Ok((needed > available).then_some(grade))
    }

    pub(super) fn race_schedule(&self, day: u8) -> Result<Schedule> {
        // 不含剧本状态的引擎帧仅能列出底座候选，不能按此续跑或写入赛果。
        if self.construction.is_none() {
            return Schedule::current(&self.base);
        }
        if self.races.target_today(self.race_targets(day)?, day)? {
            return Ok(if day > 72 { Schedule::Final } else { Schedule::Target });
        }
        if !self.race_command_enabled() || !self.calendar_open() {
            return Ok(Schedule::None);
        }
        let required = self.required_grade(day)?;
        let mut allowed = false;
        for program in calendar::programs(self.taiwan_training)? {
            if required.is_none_or(|grade| program.grade <= grade) && self.permits(program, day, self.fans)? {
                allowed = true;
                break;
            }
        }
        Ok(match (required, allowed) {
            (Some(_), true) => Schedule::Required,
            (None, true) => Schedule::Optional,
            (_, false) => Schedule::None,
        })
    }

    /// 当日固定目标赛的候选编号与所需最高名次。名次为零表示仅要求出赛。
    pub fn target_programs(&self) -> Result<Vec<(u32, u16)>> {
        let day = self.day()?;
        self.race_context(day)?;
        let targets = self.race_targets(day)?;
        if !self.races.target_today(targets, day)? {
            return Ok(Vec::new());
        }
        Ok(targets
            .iter()
            .filter(|t| self.races.today.branch.is_none_or(|v| v == Branch::Target(t.program)))
            .map(|t| (t.program, t.max_rank))
            .collect())
    }

    /// 登记主表中有多个等级的目标赛档位。实际节目编号仍须随最终赛果提供。
    pub fn set_target_race_grade(&mut self, day: u8, grade: u8) -> Result<()> {
        self.require_observed()?;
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

    pub(super) fn has_enough_fans(&self) -> Result<bool> {
        let Some(fans) = self.fans else {
            return Ok(true);
        };
        for (id, _) in self.target_programs()? {
            if fans >= self.program(id)?.need_fans {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 登记已知的目标赛未能报名且育成结束。仅接受目标赛主页禁用比赛或确认粉丝不足的局面。
    pub fn record_missed_target(&mut self, day: u8) -> Result<()> {
        self.race_context(day)?;
        ensure!(!self.target_programs()?.is_empty(), "当前不是固定目标赛");
        ensure!(
            !self.race_command_enabled() || !self.has_enough_fans()?,
            "未确认本场目标无法报名"
        );
        self.races.failure = Some(CareerFailure::NotEntered);
        Ok(())
    }

    pub(super) fn prepare_entry(&self, day: u8, action: &Action) -> Result<Entry> {
        let schedule = self.race_schedule(day)?;
        match (schedule, action) {
            (Schedule::Target, Action::TargetRace) | (Schedule::Final, Action::FinalRace) => {
                let mut eligible = false;
                for (id, _) in self.target_programs()? {
                    let program = calendar::program(self.taiwan_training, id)?;
                    if self.races.today.grade.is_some_and(|g| program.tier() != Some(g)) {
                        continue;
                    }
                    if program.need_fans == 0 || self.fans.is_some_and(|fans| fans >= program.need_fans) {
                        eligible = true;
                        break;
                    }
                }
                ensure!(eligible, "目标赛缺少赛前粉丝数或尚未达到参赛要求");
            }
            (Schedule::Required | Schedule::Optional, Action::Race) => {
                ensure!(
                    self.races.today.offered.is_some(),
                    "自选赛需要实际可报清单，请先调用 set_race_entries"
                );
                ensure!(self.fans.is_some(), "自选赛需要赛前粉丝数");
            }
            _ => bail!("比赛类别与当日目标不符"),
        }
        Ok(Entry { schedule, fans: self.fans })
    }

    pub(super) fn validate_finish(&self, entry: Entry, record: &RaceRecord) -> Result<()> {
        let day = self.day()?;
        ensure!(record.day == day && self.stage == Stage::End, "赛果与当前回合不符");
        let program = calendar::program(self.taiwan_training, record.program_id)?;
        ensure!(record.rank > 0 && record.rank <= program.field_size, "赛果名次越界");
        ensure!(entry.fans.is_none_or(|n| record.fans >= n), "赛后粉丝少于赛前");
        ensure!(
            entry.fans.unwrap_or_default() >= program.need_fans,
            "赛前粉丝未达到报名条件"
        );
        ensure!(day <= 60 || record.development == 0, "建设结束后不能再获得发展 Pt");
        let expected = match entry.schedule {
            Schedule::Target | Schedule::Final => {
                if entry.schedule == Schedule::Final {
                    for prior in [74, 76].into_iter().filter(|&t| t < day) {
                        ensure!(
                            self.races
                                .history
                                .iter()
                                .any(|r| r.day == prior && r.goal == RaceGoal::Met),
                            "T{day} 缺少 URA 前序 T{prior} 的晋级赛果"
                        );
                    }
                }
                let target = self.races.target(self.race_targets(day)?, program.id)?;
                if let Some(grade) = self.races.today.grade {
                    ensure!(program.tier() == Some(grade), "实际比赛与目标等级不符");
                }
                if target.max_rank == 0 || record.rank <= target.max_rank {
                    RaceGoal::Met
                } else {
                    RaceGoal::Failed
                }
            }
            Schedule::Optional | Schedule::Required => {
                ensure!(self.permits(&program, day, entry.fans)?, "该日不能报名实际自选赛");
                if let Some(grade) = self.required_grade(day)? {
                    ensure!(program.grade <= grade, "本次比赛未满足限期所需等级");
                }
                RaceGoal::NotRequired
            }
            Schedule::None => bail!("本回合没有比赛"),
        };
        ensure!(record.goal == expected, "赛果与目标名次或比赛类型矛盾");
        ensure!(self.last_race().is_none_or(|prev| prev.day < day), "本回合已结算过比赛");
        Ok(())
    }

    pub(super) fn record_race(&mut self, record: RaceRecord) {
        self.fans = Some(record.fans);
        if record.rank == 1 {
            let turn = self.base.turn;
            self.base.uma.set_race(turn);
        }
        if record.goal == RaceGoal::Failed {
            self.races.failure = Some(CareerFailure::Target);
        }
        self.races.history.push(record);
    }

    pub(super) fn check_race_deadline(&mut self, day: u8) -> Result<()> {
        if let Some(fans) = self.races.today.post_fans {
            self.fans = Some(fans);
        }
        if let Some(deadline) = self.deadline(day)? {
            self.races.check_deadline(day, &self.base, deadline, self.fans)?;
        }
        Ok(())
    }
}
