//! 回合动作的唯一准入规则。实际主页指令只约束当前回合，换回合后清除。

use std::sync::OnceLock;

use anyhow::{Context, Result, bail, ensure};

use super::bounded::Bounded;
use super::construction::PlanChoices;
use super::racing::{Aptitudes, HomeInput};
use super::schedule::{Schedule, camp, island_day};
use super::{Action, IslandGame, Stage};

/// 外出追加发展 Pt 对下一次可用岛训券的影响。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TicketEffect {
    Unchanged,
    Earlier,
    Wasted,
}

// 五训、休息、两种外出、保健室、岛训和自选赛。合宿外出替换休息和外出，强制赛独占当日。
const MAX_TURN_ACTIONS: usize = 11;
type TurnActions = Bounded<Action, MAX_TURN_ACTIONS>;

/// 决策点按原序持有候选，训练员只借用切片。
pub(super) enum DecisionActions {
    Train(TurnActions),
    Greedy(Action),
    Plans(Vec<Action>),
}

impl DecisionActions {
    pub(super) fn as_slice(&self) -> &[Action] {
        match self {
            Self::Train(actions) => actions.as_slice(),
            Self::Greedy(action) => std::slice::from_ref(action),
            Self::Plans(actions) => actions,
        }
    }

    pub(super) fn into_vec(self) -> Vec<Action> {
        match self {
            Self::Plans(actions) => actions,
            other => other.as_slice().to_vec(),
        }
    }
}

/// 当前主页允许的指令。显式禁用项优先于启用项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeCommands {
    enabled: Vec<u16>,
    island_blocked: bool,
}

impl HomeCommands {
    /// `enabled` 只收录启用的主页指令，`disabled` 是两类禁用信息的并集。
    pub fn new(enabled: &[u16], disabled: &[u16], special_home_id: Option<u8>) -> Self {
        // 主页只提供准入集合，行动顺序由 turn_actions 决定。
        let mut enabled: Vec<_> = enabled.iter().copied().filter(|id| !disabled.contains(id)).collect();
        enabled.sort_unstable();
        enabled.dedup();
        Self {
            enabled,
            island_blocked: matches!(special_home_id, Some(1 | 2 | 7 | 8)),
        }
    }

    pub(super) fn allows(&self, id: u16) -> bool {
        self.enabled.contains(&id) && !(id == 3101 && self.island_blocked)
    }

    fn enable(&mut self, action: Action, day: u8) -> Result<()> {
        let id = action.command_id(day)?.context("主页行动缺少指令编号")?;
        if let Err(index) = self.enabled.binary_search(&id) {
            self.enabled.insert(index, id);
        }
        Ok(())
    }

    fn from_input(home: &HomeInput) -> Result<Self> {
        let special = home
            .special_home_id
            .map(u8::try_from)
            .transpose()
            .context("特殊主页编号越界")?;
        ensure!(!home.enabled_commands.is_empty(), "缺少启用的主页指令");
        Ok(Self::new(&home.enabled_commands, &home.disabled_commands, special))
    }
}

/// 同一行动决策点的只读准入。每个候选独立检查，按需复用成功查询的赛程。
pub(crate) struct Admission<'a> {
    game: &'a IslandGame,
    schedule: OnceLock<Schedule>,
}

impl<'a> Admission<'a> {
    /// 将赛程的有效期限定在当前局面的只读借用内。
    pub(crate) fn new(game: &'a IslandGame) -> Self {
        Self {
            game,
            schedule: OnceLock::new(),
        }
    }

    fn schedule(&self, day: u8) -> Result<Schedule> {
        if let Some(&timing) = self.schedule.get() {
            return Ok(timing);
        }
        let timing = self.game.decision_schedule(day)?;
        Ok(*self.schedule.get_or_init(|| timing))
    }

    /// 按当前指令和赛程检查动作，返回本次检查所依据的局面。
    pub(super) fn admit(&self, action: &Action) -> Result<&'a IslandGame> {
        self.game.ensure_action_with(action, |day| self.schedule(day))?;
        Ok(self.game)
    }

    /// 按本次准入的赛程选择报名节目，预览发展 Pt、粉丝、奖励档位及赛后倍率。
    pub(crate) fn race_preview(&self, action: &Action) -> Result<RacePreview> {
        self.game.race_preview_with(action, |day| self.schedule(day))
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
}

impl IslandGame {
    // T3 规划与行动共用主页。后四次规划已经完成当日行动，不得向下一回合传递指令。
    pub(super) fn restore_races(
        &mut self,
        home: &HomeInput,
        aptitudes: Aptitudes,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let day = self.day()?;
        match self.stage {
            Stage::Train => self.set_home_commands(day, HomeCommands::from_input(home)?)?,
            Stage::Plan if day == 3 => self.home = Some(HomeCommands::from_input(home)?),
            Stage::Plan | Stage::End => ensure!(
                home.enabled_commands.is_empty() && home.disabled_commands.is_empty(),
                "行动后不能携带已结算行动的主页指令"
            ),
            _ => bail!("当前不是主页或规划决策点"),
        }
        self.restore_calendar(home, aptitudes, warnings)
    }

    /// 返回当前主页允许的比赛行动在实际结算时采用的节目号。拒绝非比赛行动和未核实的报名。
    pub fn online_race_program(&self, action: &Action) -> Result<u32> {
        let timing = self.ensure_action_with(action, |day| self.decision_schedule(day))?;
        self.confirmed_program(timing, action)
    }

    /// 预览合法比赛行动的发展 Pt。预览不会计入建设。
    pub fn race_development_preview(&self, action: &Action) -> Result<u16> {
        Ok(self.race_preview(action)?.development)
    }

    /// 为单次比赛预览独立检查当前行动的准入条件。
    pub(super) fn race_preview(&self, action: &Action) -> Result<RacePreview> {
        self.race_preview_with(action, |day| self.decision_schedule(day))
    }

    fn race_preview_with(&self, action: &Action, schedule: impl FnOnce(u8) -> Result<Schedule>) -> Result<RacePreview> {
        ensure!(
            matches!(action, Action::TargetRace | Action::FinalRace | Action::Race),
            "不是比赛行动"
        );
        let timing = self.ensure_action_with(action, schedule)?;
        let day = self.day()?;
        let entry = self.entry_for_schedule(timing, action)?;
        Ok(RacePreview {
            development: self.race_development(day, entry.schedule)?,
            fans: entry.fans,
            tier: entry.program.tier(),
            scale: entry.prize_scale(self.base.uma.race_bonus),
        })
    }

    /// 比较领与不领两条路径，计入下次可用券前必须参加的比赛。
    pub(crate) fn outing_ticket(&self, gain: u16) -> Result<TicketEffect> {
        let state = self.progress()?;
        let Some(window) = state.window() else {
            return Ok(TicketEffect::Unchanged);
        };
        if gain == 0 || state.resources().points >= u32::from(window.target()) {
            return Ok(TicketEffect::Unchanged);
        }
        let end = window.check_point_turn();
        let (forced, train_day) = self.forced_development_before_training(end)?;
        let Some((gap, held)) = state.next_ticket(forced) else {
            return Ok(TicketEffect::Unchanged);
        };
        if u32::from(gain) < gap {
            return Ok(TicketEffect::Unchanged);
        }
        if !held {
            return Ok(TicketEffect::Earlier);
        }
        // 评价前没有机会先用券，或最后一次岛训练肯定够不到线，放弃奖励也保不住补券。
        if train_day.is_none() || (train_day == Some(end) && u32::from(self.max_island_development()?) < gap) {
            return Ok(TicketEffect::Unchanged);
        }
        Ok(TicketEffect::Wasted)
    }

    /// 为当前行动决策点安装可见主页约束。换回合后自动失效。
    pub fn set_home_commands(&mut self, turn: u8, home: HomeCommands) -> Result<()> {
        ensure!(turn == self.day()?, "主页回合不符");
        self.require_decision(turn)?;
        self.home = Some(home);
        Ok(())
    }

    // 保留当日主页的其他限制。新增指令仍须通过赛程、合宿和资源检查。
    pub(super) fn refresh_event_commands(&mut self, before: &Self) -> Result<()> {
        if self.stage != Stage::Train {
            return Ok(());
        }
        let day = self.day()?;
        let Some(home) = &mut self.home else {
            return Ok(());
        };
        if !before.base.can_friend_outing() && self.base.can_friend_outing() {
            home.enable(Action::TuckerOuting, day)?;
        }
        if before.base.uma.flags.ill.is_empty() && !self.base.uma.flags.ill.is_empty() {
            home.enable(Action::Clinic, day)?;
        }
        Ok(())
    }

    fn require_decision(&self, turn: u8) -> Result<()> {
        ensure!(self.career_failure().is_none(), "育成已结束");
        ensure!(self.stage == Stage::Train, "当前不是行动决策点");
        if let Some(state) = &self.construction {
            ensure!(state.awaiting_action(turn), "T{turn} 已行动或缺少前置步骤");
        }
        Ok(())
    }

    pub(super) fn ensure_action(&self, action: &Action) -> Result<()> {
        self.ensure_action_with(action, |day| self.decision_schedule(day))
            .map(|_| ())
    }

    fn ensure_action_with(&self, action: &Action, schedule: impl FnOnce(u8) -> Result<Schedule>) -> Result<Schedule> {
        if matches!(action, Action::Train(i) if *i >= 5) {
            bail!("训练下标越界");
        }
        let turn = self.day()?;
        self.require_decision(turn)?;
        let timing = schedule(turn)?;
        ensure!(self.admits(action, turn, timing)?, "T{turn} 不允许执行 {action}");
        Ok(timing)
    }

    fn admits(&self, action: &Action, day: u8, timing: Schedule) -> Result<bool> {
        let Some(id) = action.command_id(day)? else {
            return Ok(false);
        };
        if self.home.as_ref().is_some_and(|commands| !commands.allows(id)) {
            return Ok(false);
        }
        match timing {
            Schedule::Target => return Ok(*action == Action::TargetRace),
            Schedule::Required => return Ok(*action == Action::Race),
            Schedule::Final => return Ok(*action == Action::FinalRace),
            Schedule::Optional | Schedule::None => {}
        }
        Ok(match action {
            Action::Train(_) => true,
            Action::Race => timing == Schedule::Optional,
            Action::CampOuting => camp(day),
            Action::Clinic => !self.base.is_xiahesu() && !self.base.uma.flags.ill.is_empty(),
            Action::Rest | Action::Outing => !camp(day),
            Action::TuckerOuting => {
                !camp(day) && matches!(self.base.friend.card_id, Some(10128 | 30257)) && self.base.can_friend_outing()
            }
            Action::IslandTrain => {
                island_day(day) && self.construction.as_ref().is_some_and(|state| state.has_ticket())
            }
            _ => false,
        })
    }

    fn decision_schedule(&self, day: u8) -> Result<Schedule> {
        let timing = self.race_schedule(day)?;
        if self.construction.is_some() && matches!(timing, Schedule::Target | Schedule::Final) {
            ensure!(self.has_enough_fans()?, "当前粉丝数不足以参加目标赛");
        }
        Ok(timing)
    }

    /// 公开枚举和阶段执行在这里取得相同的候选。
    pub(super) fn decision_actions(&self) -> Result<DecisionActions> {
        match self.stage {
            Stage::Plan => {
                let fast = self.rollout_fast_plan.then_some(&self.planning);
                Ok(match self.progress()?.plans(&self.data, self.day()?, fast)? {
                    PlanChoices::Greedy(plan) => DecisionActions::Greedy(Action::Plan(plan)),
                    PlanChoices::All(plans) => DecisionActions::Plans(plans.into_iter().map(Action::Plan).collect()),
                })
            }
            Stage::Train => self.turn_actions().map(DecisionActions::Train),
            other => bail!("阶段 {other:?} 没有可选行动"),
        }
    }

    fn turn_actions(&self) -> Result<TurnActions> {
        use Action::*;
        let day = self.day()?;
        self.require_decision(day)?;
        let timing = self.decision_schedule(day)?;
        let mut actions = TurnActions::empty_with([const { Rest }; MAX_TURN_ACTIONS]);
        let others = [
            Rest,
            Outing,
            TuckerOuting,
            Clinic,
            CampOuting,
            IslandTrain,
            Race,
            TargetRace,
            FinalRace,
        ];
        for action in (0..5).map(Train).chain(others) {
            if self.admits(&action, day, timing)? {
                actions.try_push(action).context("回合行动候选数超限")?;
            }
        }
        ensure!(!actions.as_slice().is_empty(), "T{day} 的主页指令与赛程或资源冲突");
        Ok(actions)
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use umaai_core::Ill;
    use umasim::game::{FriendOutState, Game};
    use umasim::search::FlatSearchGame;
    use umasim::trainer::RandomTrainer;

    use super::*;
    use crate::game::{CareerFailure, test_game, test_race_panel};

    #[test]
    fn full_turn_keeps_all_eleven_actions_in_order() -> Result<()> {
        use Action::*;
        let mut game = test_race_panel(106201, 69)?;
        game.friend.out_state = FriendOutState::AfterUnlock;
        game.uma_mut().flags.ill = Ill::UNKNOWN;
        let expected = [
            Train(0),
            Train(1),
            Train(2),
            Train(3),
            Train(4),
            Rest,
            Outing,
            TuckerOuting,
            Clinic,
            IslandTrain,
            Race,
        ];
        assert_eq!(game.decision_actions()?.as_slice(), expected);
        assert_eq!(game.list_actions()?, expected);
        Ok(())
    }

    #[test]
    fn missed_target_ends_the_career_before_enumeration() -> Result<()> {
        let mut game = test_race_panel(106201, 70)?;
        assert_eq!(game.list_actions()?, [Action::TargetRace]);
        game.set_home_commands(70, HomeCommands::new(&[101], &[], None))?;
        assert!(game.list_actions().is_err());
        let mut rng = StdRng::seed_from_u64(42);
        let before = rng.clone();
        let mut operations = Vec::new();
        game.profile_stage(&RandomTrainer, &mut rng, |op, _| operations.push(op))?;
        assert!(operations.is_empty());
        assert_eq!(rng, before);
        assert_eq!(game.career_failure(), Some(CareerFailure::NotEntered));
        assert!(!game.next());
        Ok(())
    }

    #[test]
    fn restrictions_are_local_to_the_visible_turn() -> Result<()> {
        let mut game = test_game()?;
        let mut rng = StdRng::seed_from_u64(42);
        while game.day()? != 7 || game.stage != Stage::Train {
            if game.stage == Stage::Train {
                game.record_action(game.day()?, if game.day()? < 3 { 0 } else { 60 }, false)?;
            } else {
                game.run_stage(&RandomTrainer, &mut rng)?;
            }
            assert!(game.next());
        }
        assert!(game.list_actions()?.contains(&Action::IslandTrain));
        let enabled = [101, 105, 3101, 801, 390];
        for special in [1, 2, 7, 8] {
            game.set_home_commands(7, HomeCommands::new(&enabled, &[105], Some(special)))?;
            assert_eq!(game.list_actions()?, [Action::Train(0)]);
            let before = game.clone();
            assert!(game.apply_root_action(&Action::IslandTrain, &mut rng).is_err());
            assert!(game.record_action(7, 0, true).is_err());
            assert_eq!(game, before);
        }
        game.set_home_commands(7, HomeCommands::new(&enabled, &[3101], None))?;
        assert_eq!(game.list_actions()?, [Action::Train(0), Action::Train(1)]);
        game.uma_mut().flags.ill = Ill::UNKNOWN;
        game.friend.out_state = FriendOutState::AfterUnlock;
        assert!(game.list_actions()?.contains(&Action::TuckerOuting));
        let mut friend = game.clone();
        friend.apply_root_action(&Action::TuckerOuting, &mut rng)?;
        assert_eq!(friend.friend.out_used, [true, false, false, false, false]);
        game.apply_root_action(&Action::Clinic, &mut rng)?;
        assert!(game.uma().flags.ill.is_empty());
        assert!(game.list_actions().is_err());
        assert!(game.next());
        game.run_stage(&RandomTrainer, &mut rng)?;
        assert!(game.next());
        game.run_stage(&RandomTrainer, &mut rng)?;
        assert!(game.next());
        assert_eq!(game.day()?, 8);
        assert!(game.set_home_commands(7, HomeCommands::new(&[], &[], None)).is_err());
        assert!(game.list_actions()?.contains(&Action::IslandTrain));
        game.apply_root_action(&Action::IslandTrain, &mut rng)?;
        assert!(!game.progress()?.has_ticket());
        assert!(game.apply_root_action(&Action::IslandTrain, &mut rng).is_err());
        Ok(())
    }

    #[test]
    fn another_friend_after_tucker_does_not_hide_her_outing() -> Result<()> {
        let dir = crate::testing::data_dir();
        umaai_core::Data::init(&dir)?;
        let mut cfg = umaai::Config::load_from_data_root(&dir, None)?;
        cfg.sim.cards = vec![302424, 302464, 302484, 302564, 302574, 300214];
        let mut game = crate::build_game(&cfg, crate::IslandData::load(&dir)?.into())?;
        assert_eq!(game.friend.card_id, Some(30257));
        game.set_rule_master(17);
        let mut rng = StdRng::seed_from_u64(42);
        while game.day()? < 20 || game.stage != Stage::Train {
            if game.stage == Stage::Train {
                game.record_action(game.day()?, 0, false)?;
            } else {
                game.run_stage(&RandomTrainer, &mut rng)?;
            }
            assert!(game.next());
        }
        game.friend.out_state = FriendOutState::AfterUnlock;
        assert!(game.list_actions()?.contains(&Action::TuckerOuting));
        Ok(())
    }
}
