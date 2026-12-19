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
    // 该卡组粉丝加成 55%，三场基础粉丝分别为 2900、700、30000。
    assert_eq!(jp["fans_gained"], json!({"n":1,"mae":1275.0,"max":1275}));
    assert_eq!(tw["fans_gained"], json!({"n":2,"mae":238.0,"max":465}));
    assert_eq!(jp["fans_gained_winners"], jp["fans_gained"]);
    assert_eq!(tw["fans_gained_winners"], tw["fans_gained"]);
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
    case["turns"][0]["panels"][0]["development"] = json!(67);
    let mut audit = Audit::load(&root)?;
    audit.capture(&case.to_string())?;
    case["server"] = json!("jp");
    audit.capture(&case.to_string())?;
    let results = serde_json::to_value(audit.servers)?;
    assert_eq!(results["tw"]["five_status"][0], json!({"n":5,"mae":20.0,"max":100}));
    assert_eq!(results["tw"]["development"], json!({"n":5,"mae":0.2,"max":1}));
    assert_eq!(results["tw"]["mismatched_panels"], 1);
    assert_eq!(results["jp"]["five_status"][0]["max"], 98);
    Ok(())
}

#[test]
fn captured_panels_match_across_training_modes_levels_and_facilities() -> Result<()> {
    let root = testing::repo_root();
    let report = serde_json::to_value(inspect(&root, &root.join("crates/island-tools/tests/captures_2c"))?)?;
    let tw = &report["tw"];
    // 满档 T1 普通、T65 岛训、T75 合宿跨 1200。实级 T19/41 海之家 2/3，T41/53 熟练 4/5。
    assert_eq!(tw["skipped_frames"], 1);
    assert_eq!(tw["mismatched_panels"], 0);
    let exact = json!({"n":58,"mae":0.0,"max":0});
    for i in 0..5 {
        assert_eq!(tw["five_status"][i], exact);
    }
    for stat in ["skill_pt", "vital", "failure_rate", "development"] {
        assert_eq!(tw[stat], exact, "{stat}");
    }
    // 卡组加成 56%。T42 短途 D、T48 长途 E、T70 有马纪念分别预估 3194、2948、49140。
    assert_eq!(tw["fans_gained"], json!({"n":3,"mae":4144.0 / 3.0,"max":2160}));
    assert_eq!(tw["fans_gained_winners"], json!({"n":1,"mae":468.0,"max":468}));
    Ok(())
}

#[test]
fn actual_levels_are_required_to_reproduce_underlevelled_panels() -> Result<()> {
    let root = testing::repo_root();
    let text = fs::read_to_string(root.join("crates/island-tools/tests/captures_2c/batch2.jsonl"))?;
    let cases: Vec<Value> = text
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<_>>()?;
    for (index, slot, card, full) in [(0, 2, 100030, 20), (0, 3, 200730, 25), (1, 2, 100490, 20)] {
        let mut case = cases[index].clone();
        assert_eq!(case["cards"][slot], card);
        case["card_levels"][slot] = json!(full);
        let mut audit = Audit::load(&root)?;
        audit.capture(&case.to_string())?;
        let report = serde_json::to_value(audit.servers)?;
        assert_ne!(report["tw"]["mismatched_panels"], 0, "卡号 {card}");
    }
    let mut audit = Audit::load(&root)?;
    for mut case in cases {
        case.as_object_mut().context("实录")?.remove("card_levels");
        audit.capture(&case.to_string())?;
    }
    let report = serde_json::to_value(audit.servers)?;
    assert_eq!(report["tw"]["vital"]["max"], 1);
    assert_ne!(report["tw"]["skill_pt"]["max"], 0);
    Ok(())
}

#[test]
fn race_only_captures_validate_levels_and_server_before_counting() -> Result<()> {
    let mut audit = Audit::load(&testing::repo_root())?;
    let text = fs::read_to_string(fixtures().join("races.jsonl"))?;
    let mut case: Value = serde_json::from_str(text.lines().next_back().context("台服赛果")?)?;
    for invalid in [
        Value::Null,
        json!([1, 1, 1, 1, 1]),
        json!([1, 1, 1, 1, 1, 1, 1]),
        json!([1, 1, 1, 1, 1, 0]),
        json!([1, 1, 1, 1, 31, 1]),
        json!([1, 1, 1, 1, 1.5, 1]),
        json!([1, 1, 1, 1, 256, 1]),
    ] {
        case["card_levels"] = invalid;
        assert!(audit.capture(&case.to_string()).is_err());
    }
    assert!(audit.servers.is_empty());
    case["card_levels"] = json!([1, 1, 1, 1, 1, 1]);
    case["cards"][0] = json!(303214);
    let error = audit.capture(&case.to_string()).unwrap_err();
    assert!(format!("{error:#}").contains("30321"));
    case["server"] = json!("jp");
    audit.capture(&case.to_string())?;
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
