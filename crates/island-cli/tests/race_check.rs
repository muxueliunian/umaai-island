//! 两种倍率只比较赛历、资格和首笔奖励。此命令不会运行训练员。

use std::process::Command;

use anyhow::Result;
use island_core::testing::repo_root;
use serde_json::{Value, json};

#[test]
fn report_keeps_both_fan_projections_and_predeclared_finals() -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_island"))
        .current_dir(repo_root())
        .args(["race-check", "tests/fixtures/experiment/tw102902.json"])
        .output()?;
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["finish"], "win_without_retry");
    assert_eq!(report["race_bonus"], 31);
    assert_eq!(report["fan_bonus"], 55);
    for (index, scale, t23, fans) in [(0, "1.00", 1086, 238391), (1, "1.11", 1205, 264610)] {
        let row = &report["projections"][index];
        assert_eq!(row["fan_scale"], scale);
        assert_eq!(row["completed"], true);
        assert_eq!(row["skill_pt"], 782);
        assert_eq!(row["fans"], fans);
        assert_eq!(row["races"][1]["before"], t23);
        assert_eq!(row["races"][1]["need_fans"], 1000);
        assert_eq!(row["races"][12]["program_id"], 2216);
        assert_eq!(row["races"][12]["after"], fans);
        let races = row["races"].as_array().unwrap();
        assert!(races.iter().all(|r| r["eligible"] == true));
        let pt: Vec<_> = races.iter().map(|r| &r["prize"]["skill_pt"]).collect();
        assert_eq!(json!(pt), json!([39, 58, 58, 58, 45, 58, 58, 58, 58, 58, 52, 78, 104]));
    }
    Ok(())
}

#[test]
fn refuses_a_game_recording_or_missing_scenario() -> Result<()> {
    for args in [
        &["race-check"][..],
        &["race-check", "tests/fixtures/continuous/dec17.json"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_island"))
            .current_dir(repo_root())
            .args(args)
            .output()?;
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    Ok(())
}
