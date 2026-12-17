use serde_json::{Value, json};

use super::*;

fn frame(seq: u64, day: u8, phase: &str) -> Value {
    let pending = match phase {
        "event" => json!({"event": 3000, "story": 501029100, "choices": 1, "timing": 1, "support": 0}),
        "choice" => json!({"event": 20000, "story": 801052002, "choices": 2, "timing": 1, "support": 30019}),
        _ => Value::Null,
    };
    let endpoint = match (seq, phase) {
        (_, "finish") => "finish",
        (1, "event") => "start",
        _ => "check_event",
    };
    let state = match phase {
        "plan" => 35,
        "finish" => 11,
        _ => 1,
    };
    let normal = [101, 105, 102, 103, 106];
    let commands: Vec<_> = normal.iter().map(|&id| command(id, true)).collect();
    json!({
        "version": 1, "displayOnly": true, "seq": seq, "day": day, "phase": phase, "endpoint": endpoint,
        "pending": pending, "request": {"choice": 2, "viewer": "private"},
        "baseGame": {
            "scenarioId": 11, "turn": day - 1, "playingState": state, "uma": 102902,
            "cards": [302604, 300624, 302634, 300194, 300440, 302574],
            "stats": [1202, 800, 900, 1200, 800], "limits": [2500, 2200, 2200, 2000, 1400],
            "pt": 120, "fans": 1, "vital": 80, "maxVital": 104, "motivation": 4,
            "bonds": [20, 30, 35, 0, 0, 25, 0, 0], "levels": [1, 1, 1, 1, 1],
            "tucker": {"slot": 5, "appeared": true, "unlocked": false, "step": 0},
            "training": if phase == "action" { normal.to_vec() } else { vec![] }, "disabled": [],
            "commands": commands, "enabled": [101, 102, 103, 105, 106],
            "owner": "private"
        },
        "pioneer": {
            "budget": 400, "points": 10, "tickets": null, "thresholds": [200, 400],
            "facilities": [10100, 10200, 10300, 10400, 10500, 10600],
            "plan": [], "pj": [], "house": [], "trainingExec": [0, 0, 0, 0, 0]
        },
        "history": {
            "complete": true, "races": [], "specialty": [], "ordinarySuccess": [0, 0, 0, 0, 0],
            "campSuccess": [0, 0, 0, 0, 0], "islandSuccess": 0, "meetDay": null
        }
    })
}

fn command(id: u16, enabled: bool) -> Value {
    json!({"id": id, "enabled": enabled, "failure": 0, "partners": [1, 5], "hints": [5]})
}

fn inspect(rows: &[Value], day: Option<u8>) -> Result<Value> {
    let text = rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
    Ok(serde_json::to_value(inspect_frames(text.as_bytes(), day)?)?)
}

#[test]
fn windows_keep_only_evidence_available_at_the_time() -> Result<()> {
    let mut rows = vec![frame(1, 1, "event"), frame(2, 1, "choice"), frame(3, 1, "action")];
    let prefix = inspect(&rows, Some(1))?;
    let mut tomorrow = frame(4, 2, "action");
    tomorrow["history"]["meetDay"] = json!(1);
    tomorrow["history"]["meetCommand"] = json!(101);
    rows.push(tomorrow);
    let report = inspect(&rows, Some(1))?;
    assert_eq!(report["windows"], prefix["windows"]);
    assert_eq!(report["previews"], 10);
    assert_eq!(report["choices"], 1);
    assert_eq!(report["historyComplete"], true);
    assert_eq!(report["complete"], false);
    assert_eq!(report["windows"][0]["baseGame"]["commands"], json!([]));
    assert_eq!(report["windows"][1]["baseGame"]["stats"][0], 1202);
    assert!(report["windows"][1]["pioneer"]["tickets"].is_null());
    assert!(!report.to_string().contains("private"));
    assert_eq!(inspect(&rows, None)?["windows"], json!([]));
    Ok(())
}

#[test]
fn missing_prefix_or_gap_never_regains_invented_history() -> Result<()> {
    let mut partial = frame(9, 3, "plan");
    partial["history"] = json!({"complete": false});
    let report = inspect(&[partial, frame(10, 3, "action"), frame(11, 78, "finish")], Some(3))?;
    assert_eq!(report["plans"], 1);
    assert_eq!(report["historyComplete"], false);
    assert!(report["windows"][1]["history"].is_null());
    assert_eq!(report["finish"]["pt"], 120);
    assert!(report["finish"]["races"].is_null());
    let gap = inspect(&[frame(1, 1, "event"), frame(3, 1, "action")], Some(1))?;
    assert!(gap["windows"][0]["history"].is_null());
    Ok(())
}

#[test]
fn rejects_conflicting_phases_foreknowledge_and_wrong_scenario() {
    let first = frame(1, 1, "event");
    let action = frame(2, 1, "action");
    for (path, value) in [
        ("/baseGame/scenarioId", json!(15)),
        ("/baseGame/uma", json!(102901)),
        ("/baseGame/training", json!([101])),
        ("/endpoint", json!("unknown")),
        ("/baseGame/cards/0", json!(300004)),
        ("/baseGame/disabled", json!([101])),
        ("/baseGame/turn", json!(2)),
        ("/baseGame/playingState", json!(35)),
        ("/displayOnly", json!(false)),
        ("/pending", first["pending"].clone()),
        ("/history/meetDay", json!(2)),
        ("/history/races", json!([{"day": 1, "program": 1090, "rank": 1}])),
    ] {
        let mut bad = action.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(inspect(&[first.clone(), bad], None).is_err(), "{path}");
    }
    assert!(inspect(&[first, action.clone(), action], None).is_err());
    assert!(inspect_frames(&b""[..], None).is_err());
    assert!(inspect_frames(&b"{}"[..], Some(79)).is_err());
}

#[test]
fn camp_uses_five_commands_and_race_only_ignores_the_island_flag() -> Result<()> {
    let mut camp = frame(1, 37, "action");
    let ids = [3601, 3602, 3603, 3604, 3605];
    camp["baseGame"]["training"] = json!(ids);
    camp["baseGame"]["enabled"] = json!(ids);
    camp["baseGame"]["commands"] = Value::Array(ids.into_iter().map(|id| command(id, true)).collect());
    assert_eq!(inspect(&[camp], None)?["previews"], 5);

    let mut race = frame(1, 12, "action");
    let base = &mut race["baseGame"];
    base["training"] = json!([]);
    base["enabled"] = json!([401, 3101]);
    let commands = base["commands"].as_array_mut().unwrap();
    for cmd in &mut *commands {
        cmd["enabled"] = json!(false);
    }
    commands.extend([command(401, true), command(3101, true)]);
    race["pioneer"]["tickets"] = json!(1);
    assert_eq!(inspect(std::slice::from_ref(&race), None)?["previews"], 0);
    race["baseGame"]["training"] = json!([3101]);
    assert!(inspect(&[race], None).is_err());
    Ok(())
}

#[test]
fn race_history_is_ordered_and_append_only() -> Result<()> {
    let mut result = frame(2, 1, "race");
    result["baseGame"]["playingState"] = json!(4);
    result["endpoint"] = json!("race_end");
    let race = json!({"day": 1, "program": 1090, "rank": 3});
    result["history"]["races"] = json!([race]);
    let mut next = frame(3, 2, "action");
    next["history"]["races"] = json!([race]);
    let mut rows = [frame(1, 1, "event"), result, next];
    assert_eq!(inspect(&rows, Some(2))?["windows"][0]["history"]["races"][0]["rank"], 3);
    for invalid in [
        json!([]),
        json!([race, race]),
        json!([{"day": 1, "program": 1090, "rank": 1}]),
    ] {
        rows[2]["history"]["races"] = invalid;
        assert!(inspect(&rows, None).is_err());
    }
    rows[1]["history"]["races"][0]["rank"] = json!(0);
    assert!(inspect(&rows[..2], None).is_err());
    Ok(())
}

#[test]
fn absent_character_cannot_hide_pending_events_or_supply_an_action() {
    for (phase, source) in [("race", "race_start"), ("progress", "check_event")] {
        let mut row = frame(1, 1, "event");
        row["endpoint"] = json!(source);
        row["phase"] = json!(phase);
        row["baseGame"] = Value::Null;
        row["day"] = Value::Null;
        assert!(inspect(&[row], None).is_err());
    }
}

#[test]
fn an_action_per_day_does_not_prove_window_coverage() -> Result<()> {
    let mut rows = vec![frame(1, 1, "event")];
    rows.extend((1..=78).map(|day| frame(u64::from(day) + 1, day, "action")));
    rows.push(frame(80, 78, "finish"));
    let report = inspect(&rows, None)?;
    assert_eq!(report["actions"], 78);
    assert_eq!(report["complete"], false);
    Ok(())
}
