//! 显式情景入口只接受当前手选行动。不接入样例训练员。

use std::io::Write;
use std::process::{Command, Output, Stdio};

use anyhow::{Context, Result};
use island_core::testing::repo_root;

fn run(file: &str, through: &str, input: &str) -> Result<Output> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_island"))
        .current_dir(repo_root())
        .args(["experiment", file, "--through", through])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if !input.is_empty() {
        child.stdin.take().context("终端输入")?.write_all(input.as_bytes())?;
    }
    Ok(child.wait_with_output()?)
}

#[test]
fn first_turn_emits_only_the_requested_experiment() -> Result<()> {
    let file = "tests/fixtures/experiment/tw102902.json";
    for (index, action) in [("5\n", "rest"), ("6\n", "outing")] {
        let first = run(file, "1", index)?;
        assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
        let out = String::from_utf8(first.stdout)?;
        assert!(out.contains(r#""kind":"debut""#));
        assert!(out.contains(&format!(r#""kind":"{action}""#)));
        assert!(out.contains("T1 行动及 End"));
        assert!(!out.contains("终局评分"));
        assert_eq!(out.as_bytes(), run(file, "1", index)?.stdout);
    }
    Ok(())
}

#[test]
fn never_accepts_a_recording_as_an_experiment_or_invents_an_action() -> Result<()> {
    let file = "tests/fixtures/experiment/tw102902.json";
    for (path, day) in [
        (file, "0"),
        (file, "79"),
        (file, "1"),
        ("tests/fixtures/continuous/dec17.json", "1"),
    ] {
        let output = run(path, day, "")?;
        assert!(!output.status.success());
        assert!(!String::from_utf8(output.stdout)?.contains("终局评分"));
    }
    Ok(())
}
