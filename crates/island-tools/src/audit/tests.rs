use island_core::testing;
use serde_json::json;

use super::*;

fn fixtures() -> PathBuf {
    testing::repo_root().join("crates/island-tools/tests/captures")
}

fn turn_six() -> Result<Value> {
    let text = fs::read_to_string(fixtures().join("turn6.json"))?;
    Ok(serde_json::from_str(&text)?)
}

#[test]
fn directory_separates_regions_and_counts_races_without_panels() -> Result<()> {
    // 实测取 tests/fixtures/race_results.json；构造的前后状态中不使用剧情粉丝计算赛果。
    let root = testing::repo_root();
    let report = serde_json::to_value(inspect(&root, &fixtures())?)?;
    let jp = &report["jp"];
    let tw = &report["tw"];
    assert_eq!(jp["fans_gained"], json!({"n":1,"mae":234.0,"max":234}));
    assert_eq!(tw["fans_gained"], json!({"n":2,"mae":660.0,"max":1290}));
    assert_eq!(jp["skipped_frames"], 1);
    assert_eq!(tw["skipped_frames"], 2);
    for stat in ["skill_pt", "vital", "failure_rate", "development"] {
        assert_eq!(jp[stat], json!({"n":0,"mae":null,"max":null}));
        assert_eq!(tw[stat]["n"], 5);
    }
    for i in 0..5 {
        assert_eq!(jp["five_status"][i]["n"], 0);
        assert_eq!(tw["five_status"][i]["n"], 5);
    }
    Ok(())
}

#[test]
fn regional_panel_values_are_independent_of_after_and_observed_gains() -> Result<()> {
    // tests/fixtures/{continuous,training}/dec17.json T6。台服指令 101 速度实测 15。
    let root = testing::repo_root();
    let report = serde_json::to_value(inspect(&root, &fixtures().join("turn6.json"))?)?;
    assert_eq!(report["tw"]["five_status"][0]["max"], 0);
    let mut case = turn_six()?;
    case["turns"][0]["after"]["five_status"][0] = json!(1000);
    case["turns"][0]["panels"][0]["five_status"][0] = json!(115);
    let mut audit = Audit::load(&root)?;
    audit.capture(&case.to_string())?;
    case["server"] = json!("jp");
    audit.capture(&case.to_string())?;
    let results = serde_json::to_value(audit.servers)?;
    assert_eq!(results["tw"]["five_status"][0], json!({"n":5,"mae":20.0,"max":100}));
    assert_eq!(results["jp"]["five_status"][0]["max"], 98);
    Ok(())
}

#[test]
fn missing_values_skip_once_but_invalid_partial_panels_fail() -> Result<()> {
    let mut audit = Audit::load(&testing::repo_root())?;
    let mut case = turn_six()?;
    case["turns"][0]["panels"].as_array_mut().context("面板")?.pop();
    audit.capture(&case.to_string())?;
    case["turns"][0]["panels"] = Value::Null;
    audit.capture(&case.to_string())?;
    case["turns"][0]["context"]["bonds"][0] = json!(101);
    assert!(audit.capture(&case.to_string()).is_err());
    let mut case = turn_six()?;
    case["turns"][0]["context"] = Value::Null;
    audit.capture(&case.to_string())?;
    case["turns"][0]["panels"][1]["command_id"] = json!(101);
    assert!(audit.capture(&case.to_string()).is_err());
    let results = serde_json::to_value(audit.servers)?;
    assert_eq!(results["tw"]["skipped_frames"], 3);
    assert_eq!(results["tw"]["skill_pt"]["n"], 0);
    Ok(())
}

#[test]
fn invalid_context_keeps_race_and_skip_counts_unchanged() -> Result<()> {
    let mut audit = Audit::load(&testing::repo_root())?;
    let mut case = turn_six()?;
    let frame = &mut case["turns"][0];
    frame["turn"] = json!(12);
    frame["action"] = json!(401);
    frame["race_result"] = json!({"program_id":1090,"grade":900,"rank":1,"fans_gained":1150});
    frame["panels"] = Value::Null;
    frame["context"]["bonds"][0] = json!(101);
    let error = audit.capture(&case.to_string()).unwrap_err();
    assert!(format!("{error:#}").contains("牵绊"));
    let results = serde_json::to_value(audit.servers)?;
    assert_eq!(results["tw"]["fans_gained"]["n"], 0);
    assert_eq!(results["tw"]["skipped_frames"], 0);
    Ok(())
}

#[test]
fn required_keys_and_values_are_checked_before_counting() -> Result<()> {
    let valid = turn_six()?;
    let mut audit = Audit::load(&testing::repo_root())?;
    for (path, key) in [
        ("", "server"),
        ("/turns/0", "context"),
        ("/turns/0", "panels"),
        ("/turns/0/before/construction", "last_result"),
        ("/turns/0/after/construction", "period"),
    ] {
        let mut bad = valid.clone();
        let object = bad
            .pointer_mut(path)
            .and_then(Value::as_object_mut)
            .context("夹具对象")?;
        assert!(object.remove(key).is_some());
        assert!(audit.capture(&bad.to_string()).is_err(), "{key}");
    }
    for (path, value) in [
        ("/server", Value::Null),
        ("/server", json!("global")),
        ("/server", json!({"tw":null})),
        ("/inherit", json!([[15, 3, 0, 0, 0], [0, 30, 0, 0, 30, 30]])),
        ("/scenario_id", json!(12)),
        ("/cards/0", json!(302608)),
        ("/turns/0/turn", json!(79)),
        ("/turns/0/stage", json!("End")),
        ("/turns/0/after/motivation", json!(0)),
        ("/turns/0/context/seats/0/cards", json!([0, 0])),
        ("/turns/0/context/seats/0", json!([[4], 0])),
        ("/turns/0/panels/0/command_id", json!(3601)),
        ("/turns/0/panels/0/failure_rate", json!(101)),
        ("/turns/0/panels/0/five_status", json!([1, 2, 3, 4])),
    ] {
        let mut bad = valid.clone();
        *bad.pointer_mut(path).context("夹具字段")? = value;
        assert!(audit.capture(&bad.to_string()).is_err(), "{path}");
    }
    Ok(())
}

#[test]
fn island_is_optional_on_ticket_days_and_camp_replaces_all_five_commands() -> Result<()> {
    let mut audit = Audit::load(&testing::repo_root())?;
    let mut case = turn_six()?;
    case["turns"][0]["before"]["construction"]["tickets"] = json!(1);
    audit.capture(&case.to_string())?;
    let panels = case["turns"][0]["panels"].as_array_mut().context("面板")?;
    let mut island = panels[0].clone();
    island["command_id"] = json!(3101);
    panels.push(island);
    audit.capture(&case.to_string())?;
    let mut case = turn_six()?;
    let frame = &mut case["turns"][0];
    frame["turn"] = json!(37);
    frame["action"] = json!(3602);
    frame["context"]["training_levels"] = json!([5, 5, 5, 5, 5]);
    for state in ["before", "after"] {
        frame[state]["construction"]["period"] = json!(4);
        frame[state]["construction"]["last_result"] = json!([3, 2]);
    }
    for i in 0..5 {
        frame["panels"][i]["command_id"] = json!(3601 + i);
    }
    audit.capture(&case.to_string())?;
    case["turns"][0]["action"] = json!(801);
    assert!(audit.capture(&case.to_string()).is_err());
    let results = serde_json::to_value(audit.servers)?;
    assert_eq!(results["tw"]["development"]["n"], 16);
    Ok(())
}

#[test]
fn ura_requires_racing_even_without_a_recorded_result() -> Result<()> {
    let mut audit = Audit::load(&testing::repo_root())?;
    let text = fs::read_to_string(fixtures().join("races.jsonl"))?;
    let mut jp: Value = serde_json::from_str(text.lines().next().context("日服赛果")?)?;
    jp["turns"][0]["race_result"] = json!([633, 300, 1, 5994]);
    assert!(audit.capture(&jp.to_string()).is_err());
    let mut tw: Value = serde_json::from_str(text.lines().next_back().context("台服赛果")?)?;
    tw["turns"][1].as_object_mut().context("T78")?.remove("race_result");
    audit.capture(&tw.to_string())?;
    for turn in [74, 76, 78] {
        tw["turns"][1]["turn"] = json!(turn);
        for action in [3601, 3606, 801] {
            tw["turns"][1]["action"] = json!(action);
            assert!(audit.capture(&tw.to_string()).is_err(), "T{turn} 指令 {action}");
        }
    }
    Ok(())
}

#[test]
fn jsonl_keeps_physical_line_numbers_and_checks_program_grade() -> Result<()> {
    let mut audit = Audit::load(&testing::repo_root())?;
    let path = fixtures().join("races.jsonl");
    let text = fs::read_to_string(&path)?.replace("\"grade\":900", "\"grade\":300");
    let error = audit.read(&path, &text).unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("第 3 行") && message.contains("T12") && message.contains("档位"));
    Ok(())
}
