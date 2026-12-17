//! 单独验收连续实录，不启动在线决策或任何训练员。

use std::process::{Command, Output};

use anyhow::Result;
use island_core::testing::repo_root;
use serde_json::{Value, json};

fn run(args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_island"))
        .current_dir(repo_root())
        .args(["replay", "tests/fixtures/continuous/dec17.json"])
        .args(args)
        .output()?)
}

#[test]
fn verified_prefix_and_full_career() -> Result<()> {
    for (args, days, plans, reviews, pt) in [
        (&["--through", "12"][..], 12, 2, 1, 329),
        (&["--through", "41"][..], 41, 4, 3, 1307),
        (&[][..], 78, 5, 5, 4144),
    ] {
        let output = run(args)?;
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let row: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(row["through"], json!(days));
        assert_eq!(row["plans"], json!(plans));
        assert_eq!(row["reviews"], json!(reviews));
        assert_eq!(row["skill_pt"], json!(pt));
    }
    Ok(())
}

#[test]
fn invalid_range_does_not_report_success() -> Result<()> {
    for args in [
        ["--through", "0"],
        ["--through", "79"],
        ["--through", "x"],
        ["--turn", "12"],
    ] {
        let output = run(&args)?;
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    Ok(())
}
