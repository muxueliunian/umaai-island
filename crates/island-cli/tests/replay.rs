//! 通用帧的端到端装配检查。夹具为合成数据，不含实机账号或对局。

use std::process::Command;

use anyhow::Result;
use island_core::testing::repo_root;
use serde_json::{Value, json};

#[test]
fn replay_recovers_from_wrong_scenario_and_emits_only_one_final() -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_island"))
        .current_dir(repo_root())
        .args(["online", "--root", "tests/fixtures/replay"])
        .output()?;
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let records = std::str::from_utf8(&output.stdout)?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()?;
    let kinds: Vec<_> = records.iter().map(|record| record["type"].as_str()).collect();
    assert_eq!(kinds, ["info", "error", "decision", "final"].map(Some));
    assert!(records.iter().all(|record| record["scenario"] == "island"));
    assert_eq!(records[2]["turn"], json!(32));
    assert_eq!(records[3]["turn"], json!(77));
    assert_eq!(records[3]["accepted"], json!(true));
    Ok(())
}
