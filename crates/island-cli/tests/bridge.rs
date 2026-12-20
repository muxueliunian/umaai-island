//! 让真实子进程逐行交互，检查响应在下一次请求或 EOF 前已经可读。

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use anyhow::{Context, Result};
use island_core::testing;
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(60);

struct Bridge {
    child: Child,
    lines: Receiver<std::io::Result<String>>,
}

impl Bridge {
    fn start() -> Result<Self> {
        let mut child = Command::new(env!("CARGO_BIN_EXE_island-bridge"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().context("缺少桥接输出管道")?;
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self { child, lines })
    }

    fn line(&mut self, line: &str) -> Result<Value> {
        let stdin = self.child.stdin.as_mut().context("桥接输入管道已关闭")?;
        writeln!(stdin, "{line}")?;
        stdin.flush()?;
        let response = self.lines.recv_timeout(TIMEOUT)??;
        serde_json::from_str(&response).with_context(|| format!("stdout 非单行 JSON 响应：{response}"))
    }

    fn send(&mut self, request: &Value) -> Result<Value> {
        let response = self.line(&request.to_string())?;
        assert_eq!(response["id"], request["id"], "{response}");
        Ok(response)
    }

    fn reject(&mut self, request: &Value, kind: &str) -> Result<Value> {
        let response = self.send(request)?;
        assert_eq!(response["ok"], false, "{response}");
        assert_eq!(response["error"]["kind"], kind, "{response}");
        assert!(response.get("action").is_none() && response.get("targets").is_none());
        Ok(response)
    }

    fn finish(mut self) -> Result<()> {
        assert!(
            matches!(self.lines.recv_timeout(TIMEOUT), Err(RecvTimeoutError::Disconnected)),
            "进程未关闭 stdout 或有多余输出"
        );
        assert!(self.child.wait()?.success());
        Ok(())
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        // 断言失败或等待超时时也回收进程。
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn init() -> Result<Value> {
    Ok(json!({
        "id": "init-1", "cmd": "init", "protocol_version": 1, "region": "tw",
        "scenario_id": 11, "threads": 2, "data_root": testing::data_dir().canonicalize()?
    }))
}

// captures_2c/batch1.json 的首张面板，补入同局 T1 行动前可见的编组等级、适性、站位、上限及主页指令。
// 关联键为测试值。夹具不包含执行过的动作、回执或后续状态。
fn turn_one() -> Result<Value> {
    Ok(serde_json::from_str(include_str!("bridge_t1.json"))?)
}

#[test]
fn process_recovers_from_invalid_lines_and_honors_shutdown_before_eof() -> Result<()> {
    let mut bridge = Bridge::start()?;
    bridge.reject(&turn_one()?, "invalid_request")?;
    let broken = bridge.line("{")?;
    assert_eq!(broken["ok"], false);
    assert_eq!(broken["error"]["kind"], "invalid_request");

    let init = init()?;
    let response = bridge.send(&init)?;
    assert_eq!(response["ok"], true, "{response}");
    for field in ["protocol_version", "region", "scenario_id"] {
        assert_eq!(response[field], init[field]);
    }
    for field in [
        "taiwan_training",
        "actual_card_levels",
        "no_tucker",
        "panel_verify",
        "plan_stage",
    ] {
        assert_eq!(response["capabilities"][field], true, "{response}");
    }
    bridge.reject(&init, "invalid_request")?;
    let mut bad = turn_one()?;
    bad["correlation"]["turn"] = json!(2);
    bridge.reject(&bad, "invalid_request")?;
    bad["correlation"] = json!({"chara_epoch": 1, "turn": 1, "stage": "plan", "decision_seq": 1});
    bridge.reject(&bad, "invalid_request")?;
    let bye = bridge.send(&json!({"id":"bye", "cmd":"shutdown"}))?;
    assert_eq!(bye["ok"], true, "{bye}");
    bridge.finish()
}

#[test]
fn missing_facts_stop_decisions_and_repeated_requests_ignore_failed_frames() -> Result<()> {
    let mut bridge = Bridge::start()?;
    let ready = bridge.send(&init()?)?;
    assert_eq!(ready["ok"], true, "{ready}");
    let mut request = turn_one()?;
    let mut bad_search = request.clone();
    bad_search["search"]["darc"] = json!("false");
    bridge.reject(&bad_search, "invalid_request")?;
    bad_search["search"]["darc"] = json!(false);
    bad_search["search"]["verify_panels"] = json!(false);
    bridge.reject(&bad_search, "invalid_request")?;
    bad_search["search"]["verify_panels"] = json!(true);
    bad_search["search"]["search_n"] = json!(4097);
    bridge.reject(&bad_search, "invalid_request")?;
    let mut unknown = request.clone();
    unknown["tucker"]["next"] = Value::Null;
    bridge.reject(&unknown, "incomplete_state")?;
    let mut bad_level = request.clone();
    bad_level["deck"]["card_levels"][4] = json!(31);
    bridge.reject(&bad_level, "unsupported_deck")?;
    let mut missing = request.clone();
    missing["observed_panels"].as_array_mut().context("缺少面板")?.pop();
    bridge.reject(&missing, "incomplete_state")?;

    for (card, key) in [(300914, "friend_counts"), (301374, "group_buff_active")] {
        let mut bad = request.clone();
        bad["deck"]["cards"][0] = json!(card);
        bad["state"][key] = Value::Null;
        bridge.reject(&bad, "incomplete_state")?;
    }
    let mut camp = request.clone();
    camp["correlation"]["turn"] = json!(38);
    camp["state"]["turn"] = json!(38);
    camp["construction"]["tickets"] = Value::Null;
    bridge.reject(&camp, "incomplete_state")?;

    for (budget, source) in [(0, "baseline"), (4, "search")] {
        request["search"]["search_n"] = json!(budget);
        let mut first = bridge.send(&request)?;
        assert_eq!(first["ok"], true, "{first}");
        assert_eq!(first["correlation"], request["correlation"]);
        assert_eq!(first["decision_source"], source);
        assert_eq!(first["panel_verify"], json!({"checked": 5, "mismatches": []}));
        assert_eq!(first["diagnostics"]["candidate_count"], 7);
        let index = first["diagnostics"]["chosen_index"].as_u64().context("缺少中选下标")? as usize;
        assert!(first["action"].is_object());
        assert_eq!(first["action"], first["diagnostics"]["candidates"][index]["action"]);

        let mut changed = request.clone();
        changed["observed_panels"][0]["five_status"][0] = json!(13);
        let rejected = bridge.reject(&changed, "panel_mismatch")?;
        let diff = rejected["error"]["details"]["mismatches"]
            .as_array()
            .context("缺少面板差异")?;
        assert_eq!(diff.len(), 1, "{rejected}");
        assert_eq!(diff[0]["command_id"], 101);
        assert_eq!(diff[0]["field"], "five_status[0]");
        assert_eq!(diff[0]["expected"], 13);
        assert_eq!(diff[0]["actual"], 12);

        let mut repeat = bridge.send(&request)?;
        let mut flagged = request.clone();
        flagged["search"]["darc"] = json!(true);
        let mut stateless = bridge.send(&flagged)?;
        for response in [&mut first, &mut repeat, &mut stateless] {
            assert!(response["diagnostics"]["elapsed_ms"].is_u64());
            response["diagnostics"]["elapsed_ms"] = Value::Null;
        }
        assert_eq!(first, repeat);
        assert_eq!(first, stateless);
    }

    drop(bridge.child.stdin.take());
    bridge.finish()
}

#[test]
fn creek_t29_matches_all_six_panels_before_search() -> Result<()> {
    // run-20261220-064716.turns.jsonl，seq 127。T28 的事件 11291 已在上一帧赋予状态 12。
    let mut request: Value = serde_json::from_str(include_str!("bridge_t29.json"))?;
    let mut bridge = Bridge::start()?;
    assert_eq!(bridge.send(&init()?)?["ok"], true);
    let response = bridge.send(&request)?;
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["panel_verify"], json!({"checked": 6, "mismatches": []}));
    assert_eq!(response["decision_source"], "search");

    // 只移除状态 12，五训应再次全部失配，岛训练不受影响。
    request["state"]["chara_effects"] = json!([26]);
    let rejected = bridge.reject(&request, "panel_mismatch")?;
    let differences = rejected["error"]["details"]["mismatches"]
        .as_array()
        .context("缺少差异")?;
    assert_eq!(differences.len(), 5);
    for (diff, command) in differences.iter().zip([101, 105, 102, 103, 106]) {
        assert_eq!(diff["command_id"], command);
        assert_eq!(diff["field"], "failure_rate");
        assert_eq!(diff["expected"], 2);
        assert_eq!(diff["actual"], 0);
    }
    drop(bridge.child.stdin.take());
    bridge.finish()
}

#[test]
fn plan_checks_every_edge_and_returns_ordered_targets() -> Result<()> {
    let mut bridge = Bridge::start()?;
    assert_eq!(bridge.send(&init()?)?["ok"], true);
    let request: Value = serde_json::from_str(include_str!("bridge_plan_t24.json"))?;
    let mut bad = request.clone();
    bad["planning"]["legal_upgrades"][0]["cost"] = json!(1);
    bridge.reject(&bad, "constraint_conflict")?;
    let mut bad = request.clone();
    bad["construction"]["settled"] = json!(300);
    bridge.reject(&bad, "constraint_conflict")?;
    let response = bridge.send(&request)?;
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["decision_source"], "search");
    assert_eq!(response["diagnostics"]["coarse_kept"], 4);
    let mut flagged = request.clone();
    flagged["search"]["darc"] = json!(true);
    let mut stateless = bridge.send(&flagged)?;
    stateless["diagnostics"]["elapsed_ms"] = response["diagnostics"]["elapsed_ms"].clone();
    assert_eq!(response, stateless);
    assert!(response["diagnostics"]["chosen_mean_score"].is_number());
    let targets = response["targets"].as_array().context("缺少施工清单")?;
    let edges = request["planning"]["legal_upgrades"].as_array().context("缺升级图")?;
    let mut spent = 0;
    let mut selected = Vec::new();
    assert!(!targets.is_empty());
    for (rank, item) in targets.iter().enumerate() {
        assert_eq!(item["priority"], rank + 1);
        let facility = &item["facility_id"];
        assert!(!selected.contains(&facility));
        selected.push(facility);
        let edge = edges
            .iter()
            .find(|e| &e["facility_id"] == facility && e["target_state_id"] == item["target_state_id"])
            .context("未在升级图中找到目标")?;
        spent += edge["cost"].as_u64().context("缺费用")?;
    }
    assert!(spent <= 600);
    for edge in edges {
        let id = &edge["facility_id"];
        assert!(
            selected.contains(&id)
                || edges
                    .iter()
                    .any(|e| &e["facility_id"] == id && e["cost"].as_u64() > Some(600 - spent))
        );
    }
    drop(bridge.child.stdin.take());
    bridge.finish()
}
