//! # 剧本在线决策核心（`island-ai`）
//!
//! 本模板把在线侧的引擎零件接成最小可运行示例：
//! - `decide_frame`：帧 → 局面还原 → 样例训练员决策 → 决策信封的闭环；
//! - `protocol::output`：决策行 10 字段信封、握手 / 跳帧 / 终局行；
//! - `protocol::final_score`：终局帧解析与终局行；
//! - `umasim::luck`：零漂移运气追踪与 P90 重开快照。
//!
//! 帧循环归宿主（`island-cli` 给终端示例；Web / Android 自建循环），本 crate 不持有帧通道、
//! 不打印输出。

use std::sync::Arc;

use anyhow::Result;
use island_core::{IslandConfig, IslandData, IslandGame, IslandTrainer};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::{Value, json};
use umaai::protocol::{BaseParams, DecisionEnvelope, final_payload, parse_base_status, parse_final_score};
use umasim::game::{Game, Trainer};
use umasim::luck::{DecisionInput, DecisionSurface, LuckTracker, P90Config};

/// 输出信封中的无人岛标识。
pub const SCENARIO_KEY: &str = "island";

/// 决策行示例：候选与评分由剧本训练员 / 搜索给出，这里用固定值演示信封形状
#[must_use]
pub fn decision_example(turn: i32) -> Value {
    let scores = [Some(1200.0), None];
    let descriptions = ["训练".to_string(), "休息".to_string()];
    DecisionEnvelope {
        turn,
        scenario: SCENARIO_KEY,
        decision_kind: "train",
        action_index: 0,
        score: 1200.0,
        candidate_scores: &scores,
        candidate_descriptions: &descriptions,
        candidate_n: 16,
        scenario_extra: json!({"note": "template"}),
    }
    .to_json()
}

/// 运气 / P90 快照示例：每个主训练回合调用一次 `observe_decision`
pub fn luck_snapshot_example(total_turns: i32) -> Result<Value> {
    let mut tracker = LuckTracker::new(P90Config::default(), total_turns)?;
    let input = DecisionInput {
        turn: 0,
        surface: DecisionSurface::Train,
        hand_official_score: 1200.0,
        best_official_score: 1260.0,
        rollout_stdev: 90.0,
        career_failed_rate: 0.0,
        hard_quit_triggered: false,
    };
    let snapshot = tracker.observe_decision(input)?;
    Ok(json!({
        "p90_prob": snapshot.p90_prob,
        "luck_z": snapshot.luck_z,
        "quit_status": format!("{:?}", snapshot.quit_status),
    }))
}

/// 在线决策入口：一帧 `thisTurn.json` → 局面还原 → 样例训练员选动作 → 决策信封
///
/// 这是「帧 → 局面 → 决策」的最小闭环。真实剧本替换两处：`IslandGame::from_frame`
/// 里的剧本专属还原（阶段 / 人头 / 检查点），以及 `IslandTrainer` 换成手写或搜索训练员。
///
/// 样例没有执行搜索，`score` 和 `candidate_n` 归零，各候选分为 `null`。
/// 接上 [`island_core::search::search_example`] 后改用 `SearchOutput` 填候选分与样本数。
pub fn decide_frame(
    frame_json: &str,
    params: &BaseParams,
    config: &IslandConfig,
    data: Arc<IslandData>,
    decision_seed: u64,
) -> Result<Value> {
    let status = parse_base_status(frame_json)?;
    let (game, notes) = IslandGame::from_frame(&status, params, data)?;
    let actions = game.list_actions()?;
    let trainer = IslandTrainer::new(config.clone());
    let mut rng = StdRng::seed_from_u64(decision_seed);
    let action_index = trainer.select_action(&game, &actions, &mut rng)?;
    let candidate_scores = vec![None; actions.len()];
    let candidate_descriptions: Vec<String> = actions.iter().map(ToString::to_string).collect();
    Ok(DecisionEnvelope {
        turn: status.turn,
        scenario: SCENARIO_KEY,
        decision_kind: "train",
        action_index,
        score: 0.0,
        candidate_scores: &candidate_scores,
        candidate_descriptions: &candidate_descriptions,
        candidate_n: 0,
        scenario_extra: json!({"source": "demo", "warnings": notes.len()}),
    }
    .to_json())
}

/// 终局行示例：解析终局帧并判断是否可用（局号 / 剧本过滤由宿主自己加闸）
pub fn final_example(frame_json: &str, expected_scenario_id: u32) -> Result<Value> {
    let frame = parse_final_score(frame_json, expected_scenario_id)?;
    Ok(final_payload(
        frame.turn,
        SCENARIO_KEY,
        frame.is_usable(),
        None,
        None,
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 最小合法回合帧（引擎 `protocol::base` 测试帧同源；turn=32 用来区分固定 0）
    const FRAME: &str = include_str!("../../../tests/fixtures/replay/game1_turn32.json");

    /// 帧还原 + 决策闭环：回合来自帧、动作下标落在候选内
    #[test]
    fn decide_frame_reflects_frame_turn() -> Result<()> {
        let engine_dir = island_core::testing::data_dir();
        umaai_core::Data::init(&engine_dir)?;
        let cfg = umaai::Config::load_from_data_root(&engine_dir, None)?;
        let race_grades = cfg.race_grades()?.to_vec();
        let params = BaseParams {
            extra_count: cfg.inherit().extra_count,
            race_grades: &race_grades,
            friend_chara_id: 0,
            friend_first_event: 0,
        };
        let data = Arc::new(IslandData::load(&engine_dir)?);
        let config = IslandConfig::load(engine_dir.join("island_config.toml"), None)?;
        let other = include_str!("../../../tests/fixtures/replay/game1_turn31.json");
        let err = decide_frame(other, &params, &config, data.clone(), 0).unwrap_err();
        assert!(err.to_string().contains("不属于无人岛"));
        let value = decide_frame(FRAME, &params, &config, data.clone(), 0)?;
        assert_eq!(value["type"], json!("decision"));
        assert_eq!(value["scenario"], json!("island"));
        assert_eq!(value["turn"], json!(32), "回合必须来自帧，不是固定 0");
        // 爱丽数码的 T33 是固定目标赛，不能沿用通用帧中的普通训练候选。
        assert_eq!(value["action_index"], json!(0));
        assert_eq!(value["candidate_descriptions"], json!(["目标比赛"]));
        assert_eq!(value["candidate_n"], json!(0), "样例训练员无搜索样本");
        assert_eq!(value["score"], json!(0.0));
        assert_eq!(value["scenario_extra"]["source"], json!("demo"));
        assert_eq!(value["candidate_scores"], json!([null]));

        let mut invalid: Value = serde_json::from_str(FRAME)?;
        invalid["baseGame"]["turn"] = json!(56);
        invalid["baseGame"]["raceHistory"] = json!([58]);
        let err = decide_frame(&invalid.to_string(), &params, &config, data, 0).unwrap_err();
        assert!(err.to_string().contains("比赛历史"));
        Ok(())
    }

    /// 决策行固定 10 字段
    #[test]
    fn decision_has_ten_fields() {
        let value = decision_example(3);
        assert_eq!(value.as_object().expect("对象").len(), 10);
        assert_eq!(value["turn"], json!(3));
        assert_eq!(value["scenario"], json!("island"));
    }

    /// 运气快照带 P90 概率与 Z 值
    #[test]
    fn luck_snapshot_has_probability() {
        let value = luck_snapshot_example(island_core::MAX_TURN).expect("快照");
        assert!(value["p90_prob"].as_f64().is_some_and(f64::is_finite));
        assert!(value["luck_z"].as_f64().is_some_and(f64::is_finite));
    }

    /// 终局帧解析后产终局行（accepted 取 is_usable）
    #[test]
    fn final_frame_produces_final_payload() {
        let frame = include_str!("../../../tests/fixtures/replay/game1_finalScore.json");
        assert!(final_example(frame, 15).is_err());
        let value = final_example(frame, island_core::SCENARIO_ID).expect("终局帧");
        assert_eq!(value["type"], json!("final"));
        assert_eq!(value["accepted"], json!(true));
    }
}
