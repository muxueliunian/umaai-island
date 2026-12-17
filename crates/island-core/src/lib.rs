//! # 无人岛剧本核心
//!
//! 负责建设计划、进度线、评价时点与岛训券的状态推进。
//! `IslandGame` 使用引擎的局面流、事件流与独立策略流。决策流仅传给训练员。
//! 五项训练、岛合宿和岛训练先预览再结算。实录也可逐回合直接输入发展 Pt 与用券结果。

pub mod config;
pub mod data;
pub mod game;
pub mod search;
pub mod testing;
pub mod trainer;

pub use config::IslandConfig;
pub use data::IslandData;
pub use game::{
    Action, ActionOutcome, Aptitudes, BuildPlan, CareerFailure, ConstructionView, EventChoice, EventEffects,
    EventSource, Experiment, FixedEvent, HintLedger, HomeCommands, IslandGame, IslandView, KnownEvent, KnownEvents,
    LearnedSkills, RaceComparison, RaceGoal, RaceProgram, RaceRecord, RaceResult, Stage, TrainingPreview, TuckerCheck,
    TuckerChoices, TuckerRepeat, TuckerReport, build_game,
};
pub use trainer::IslandTrainer;

/// 无人岛在游戏协议中的剧本编号。
pub const SCENARIO_ID: u32 = 11;

/// 最后一个回合的零基索引。
pub const MAX_TURN: i32 = 77;
