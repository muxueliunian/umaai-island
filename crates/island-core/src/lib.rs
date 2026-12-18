//! # 无人岛剧本核心
//!
//! 负责建设计划、进度线、评价时点与岛训券的状态推进。
//! `IslandGame` 使用引擎的局面流、事件流与独立策略流。决策流仅传给训练员。
//! 五项训练、岛合宿和岛训练先预览再结算。比赛与事件经同一阶段机结算。

pub mod config;
pub mod data;
pub mod game;
pub mod search;
pub mod testing;
pub mod trainer;
pub mod value;

pub use config::{IslandConfig, IslandSearchConfig, IslandTrainerConfig};
pub use data::IslandData;
pub use game::{
    Action, Aptitudes, BuildPlan, CareerFailure, ConstructionView, HintLedger, HomeCommands, IslandGame, IslandView,
    LearnedSkills, PanelContext, PanelInput, PanelSeat, RaceGoal, RaceProgram, RaceRecord, Stage, TrainingPreview,
    TuckerChoices, build_game,
};
pub use search::IslandSearchTrainer;
pub use trainer::IslandTrainer;
pub use value::IslandValue;

/// 无人岛在游戏协议中的剧本编号。
pub const SCENARIO_ID: u32 = 11;

/// 最后一个回合的零基索引。
pub const MAX_TURN: i32 = 77;
