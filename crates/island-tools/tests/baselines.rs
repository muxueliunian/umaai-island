//! 从仓根启动独立 Release 进程，核对基准非计时字段和单次推演分配。

#![cfg(not(debug_assertions))]

use std::fs;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use island_core::testing;
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    settings: Map<String, Value>,
    profiles: Vec<Profile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    profile: String,
    uma_id: u32,
    cards: [u32; 6],
    runs: Vec<Map<String, Value>>,
    summary: Map<String, Value>,
}

fn read_report(bytes: &[u8]) -> Result<Report> {
    let mut report: Report = serde_json::from_slice(bytes)?;
    // 归档内嵌配置原文，检出时的换行格式可能不同。
    if let Some(Value::String(config)) = report.settings.get_mut("island_config") {
        *config = config.replace("\r\n", "\n");
    }
    Ok(report)
}

fn replay(archive: &str, runs: usize, settings: &[&str]) -> Result<()> {
    let root = testing::repo_root();
    let path = root.join("benchmark/baselines").join(archive);
    let mut expected = read_report(&fs::read(path)?)?;
    // 仅给归档的预期配置补入拆分前隐含的两个默认值，仍逐字核对实际配置。
    let Some(Value::String(config)) = expected.settings.get_mut("island_config") else {
        anyhow::bail!("{archive} 缺少配置原文");
    };
    let anchor = "\nhint_weight = 0.4\n";
    assert_eq!(config.matches(anchor).count(), 1, "{archive}");
    let pos = config.find(anchor).context("归档缺少灵感权重")? + anchor.len();
    config.insert_str(pos, "skilled_weight = 0.4\nhouse_upgrade_weight = 1.0\n");
    let output = Command::new(env!("CARGO_BIN_EXE_island-tools"))
        .current_dir(root)
        .args(["bench", "--profile", "all", "--seed", "1", "--runs", &runs.to_string()])
        .args(settings)
        .output()?;
    ensure!(
        output.status.success(),
        "bench {archive} 失败 {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let actual = read_report(&output.stdout)?;
    let archived_runs = expected.settings.insert("runs".into(), Value::from(runs));
    assert_eq!(actual.settings, expected.settings, "{archive}");
    assert_eq!(expected.profiles.len(), 4);
    assert_eq!(actual.profiles.len(), expected.profiles.len());
    for (mut baseline, mut result) in expected.profiles.into_iter().zip(actual.profiles) {
        let name = baseline.profile;
        assert_eq!(result.profile, name, "{archive}");
        assert_eq!(result.uma_id, baseline.uma_id, "{archive} {name}");
        assert_eq!(result.cards, baseline.cards, "{archive} {name}");
        assert_eq!(result.runs.len(), runs, "{archive} {name}");
        assert_eq!(
            archived_runs,
            Some(Value::from(baseline.runs.len())),
            "{archive} {name}"
        );
        ensure!(baseline.runs.len() >= runs, "{archive} {name} 归档局数不足");
        let full = baseline.runs.len() == runs;
        for (index, (mut old, mut new)) in baseline.runs.into_iter().zip(result.runs).enumerate() {
            let seed = index + 1;
            old.remove("elapsed_ms").context("归档缺少单局耗时")?;
            new.remove("elapsed_ms").context("复跑缺少单局耗时")?;
            assert_eq!(old.get("seed"), Some(&Value::from(seed)), "{archive} {name}");
            assert_eq!(new, old, "{archive} {name} 种子 {seed}");
        }
        if full {
            baseline.summary.remove("elapsed_ms_mean").context("归档缺少平均耗时")?;
            result.summary.remove("elapsed_ms_mean").context("复跑缺少平均耗时")?;
            assert_eq!(result.summary, baseline.summary, "{archive} {name} 汇总");
        }
    }
    Ok(())
}

#[test]
fn island_matches_all_archived_games() -> Result<()> {
    replay("island-s1-100.json", 100, &["--trainer", "island", "--threads", "4"])
}

fn replay_search(runs: usize) -> Result<()> {
    replay(
        "search-n32-no-darc-s1-20.json",
        runs,
        &["--trainer", "search", "--search-n", "32", "--no-darc", "--threads", "1"],
    )
}

#[test]
fn search_matches_first_seed_of_each_deck() -> Result<()> {
    replay_search(1)
}

#[test]
#[ignore = "四档各复跑 20 局 N32 搜索，关闭 D-ARC"]
fn search_matches_all_archived_games() -> Result<()> {
    replay_search(20)
}

#[cfg(feature = "profile-allocs")]
#[test]
fn training_previews_and_rollout_stay_within_allocation_limits() -> Result<()> {
    use island_core::Action;

    #[derive(Deserialize)]
    struct Counts {
        allocs: u64,
        reallocs: u64,
        bytes: u64,
    }

    impl Counts {
        fn calls(&self) -> u64 {
            self.allocs + self.reallocs
        }
    }

    #[derive(Deserialize)]
    struct Preview {
        action: String,
        counts: Counts,
    }

    #[derive(Deserialize)]
    struct Measurement {
        list_actions: Counts,
        action_board: Counts,
        select_action: Counts,
        rollout: Counts,
        training_preview: Vec<Preview>,
    }

    #[derive(Deserialize)]
    struct Sample {
        profile: String,
        seed: u64,
        turn: u8,
        measurement: Measurement,
    }

    // T32 实测 536 次、28,456 字节，预留平台和构建差异。
    const MAX_ROLLOUT_CALLS: u64 = 650;
    const MAX_ROLLOUT_BYTES: u64 = 36_000;

    for (turn, preview_limit) in [(32_u8, 0_u64), (65, 1)] {
        let run = |limit: u64| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_island-tools"));
            command
                .current_dir(testing::repo_root())
                .args(["profile-allocs", "--profile", "default_tucker", "--seed", "1"])
                .args(["--turn", &turn.to_string()])
                .args(["--max-preview-allocs", &limit.to_string()]);
            if turn == 32 {
                command
                    .args(["--max-rollout-allocs", &MAX_ROLLOUT_CALLS.to_string()])
                    .args(["--max-rollout-bytes", &MAX_ROLLOUT_BYTES.to_string()]);
            }
            command.output()
        };
        let output = run(preview_limit)?;
        ensure!(
            output.status.success(),
            "profile-allocs T{turn} 失败 {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let sample: Sample = serde_json::from_slice(&output.stdout)?;
        assert_eq!(sample.profile, "default_tucker");
        assert_eq!(sample.seed, 1);
        assert_eq!(sample.turn, turn);
        let measurement = sample.measurement;
        assert_eq!(measurement.action_board.calls(), 0, "T{turn} 行动面板");
        assert_eq!(measurement.select_action.calls(), 0, "T{turn} 基策选择");
        let calls = measurement.list_actions.calls();
        assert!(calls <= 1, "T{turn} 公开动作列表申请 {calls} 次");
        if turn == 32 {
            let calls = measurement.rollout.calls();
            let bytes = measurement.rollout.bytes;
            assert!((1..=MAX_ROLLOUT_CALLS).contains(&calls), "T32 单次推演申请 {calls} 次");
            assert!(
                (1..=MAX_ROLLOUT_BYTES).contains(&bytes),
                "T32 单次推演申请 {bytes} 字节"
            );
        }
        let previews = measurement.training_preview;
        assert_eq!(previews.len(), 6, "T{turn} 训练预览数");
        for action in (0..5).map(Action::Train).chain([Action::IslandTrain]) {
            let name = action.to_string();
            let preview = previews
                .iter()
                .find(|p| p.action == name)
                .with_context(|| format!("T{turn} 缺少 {name} 预览"))?;
            let calls = preview.counts.calls();
            assert!(calls <= preview_limit, "T{turn} {name} 预览申请 {calls} 次");
        }
        if turn == 65 && previews.iter().any(|p| p.counts.calls() > 0) {
            let rejected = run(0)?;
            assert!(!rejected.status.success(), "T65 预览超限应返回失败");
            let report: Sample = serde_json::from_slice(&rejected.stdout)?;
            assert_eq!(report.turn, turn);
            let failed_previews = report.measurement.training_preview;
            assert!(failed_previews.iter().any(|p| p.counts.calls() > 0));
        }
    }
    Ok(())
}
