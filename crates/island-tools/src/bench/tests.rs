use island_core::testing;
use serde_json::{Value, json};

use super::*;

fn parse(args: &[&str]) -> Result<Options> {
    Options::parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
}

#[test]
fn invalid_flags_and_seed_overflow_fail_before_simulation() {
    for args in [
        &["--runs", "0"][..],
        &["--threads", "0"],
        &["--seed", "-1"],
        &["--seed", "18446744073709551615", "--runs", "2"],
        &["--trainer", "unknown"],
        &["--server", "unknown"],
        &["--decks"],
        &["--search-stats"],
        &["--trainer", "random", "--search-n", "1"],
        &["--trainer", "search", "--darc", "--no-darc"],
        &["--seed", "1", "--seed", "1"],
        &["--out", "--darc"],
        &["--island-config"],
        &["--other"],
    ] {
        assert!(parse(args).is_err(), "{args:?}");
    }
    assert!(parse(&["--seed", "18446744073709551615"]).is_ok());
}

#[test]
fn repository_decks_use_existing_umas_cards_and_budgets() -> Result<()> {
    let root = testing::repo_root();
    let experiment = Experiment::load(&root, &parse(&[])?)?;
    let cfg = Config::load_from_data_root(testing::data_dir(), None)?;
    let all = Options::default().selected_decks(&root)?;
    assert_eq!(serde_json::to_value(&experiment.settings)?["server"], "jp");
    assert_eq!(all.len(), 4);
    let default = &all[0];
    assert_eq!(default.uma_id, cfg.sim.uma);
    assert_eq!(default.cards.as_slice(), cfg.sim.cards);
    for (spec, (name, budget)) in all.iter().zip([
        ("default_tucker", 3),
        ("no_tucker", 0),
        ("low_lb", 2),
        ("tight_race", 3),
    ]) {
        assert_eq!(spec.profile, name);
        let game = experiment.game(spec)?;
        assert_eq!(game.view().construction.context("缺少建设状态")?.deck_id, budget);
        assert_eq!(game.uma().uma_id, spec.uma_id);
        assert_eq!(game.deck().len(), 6);
        for (card, id) in game.deck().iter().zip(spec.cards) {
            assert_eq!(card.card_id * 10 + card.rank, id);
        }
    }
    assert_eq!(all[2].cards, default.cards.map(|id| id - id % 10));
    assert_eq!(all[3].uma_id, 109001);
    assert_eq!(all[3].cards, default.cards);
    assert!(parse(&["--profile", "absent"])?.selected_decks(&root).is_err());
    Ok(())
}

#[test]
fn taiwan_bench_uses_selected_deck_file_region_and_budget() -> Result<()> {
    let root = testing::repo_root();
    let mut opts = parse(&[
        "--server",
        "tw",
        "--decks",
        "decks.json",
        "--profile",
        "default_tucker",
        "--trainer",
        "search",
        "--search-n",
        "256",
    ])?;
    let exp = Experiment::load(&root, &opts)?;
    let selected = opts.selected_decks(&root.join("benchmark"))?;
    assert_eq!(selected.len(), 1);
    let settings = serde_json::to_value(&exp.settings)?;
    assert_eq!(settings["server"], "tw");
    assert_eq!(settings["search_n"], 256);
    let mut deck = selected.into_iter().next().context("缺少默认档位")?;
    let game = exp.game(&deck)?;
    opts.server = Server::Jp;
    let mut jp = Experiment::load(&root, &opts)?.game(&deck)?;
    assert_ne!(game, jp);
    jp.use_taiwan_training()?;
    assert_eq!(game, jp);
    deck.cards[0] = 303114;
    assert!(Experiment::load(&root, &opts)?.game(&deck).is_ok());
    assert!(exp.game(&deck).is_err());
    opts.decks = "absent.json".into();
    assert!(opts.selected_decks(&root).is_err());
    Ok(())
}

#[test]
fn search_arguments_override_the_loaded_configuration() -> Result<()> {
    let root = testing::repo_root();
    let mut opts = parse(&["--trainer", "search", "--search-n", "3", "--darc", "--runs", "2"])?;
    opts.overlay = Some(testing::data_dir().join(SCENARIO_CONFIG_FILE));
    let exp = Experiment::load(&root, &opts)?;
    assert_eq!(exp.settings.threads, 1);
    assert_eq!(exp.settings.search_n, 3);
    assert_eq!(exp.config.search.search_n, 3);
    assert!(exp.config.search.darc_enabled && exp.settings.darc_enabled);
    assert!(exp.settings.island_overlay.is_some());
    opts.search_n = Some(0);
    assert!(!Experiment::load(&root, &opts)?.settings.darc_enabled);
    opts.search_stats = true;
    assert!(Experiment::load(&root, &opts).is_err());
    opts.search_n = Some(3);
    assert!(Experiment::load(&root, &opts).is_err());
    opts.darc = Some(false);
    assert!(Experiment::load(&root, &opts)?.search_stats);
    opts.overlay = Some(root.join("absent.toml"));
    assert!(Experiment::load(&root, &opts).is_err());
    Ok(())
}

#[test]
fn island_run_counts_odd_speed_and_even_wisdom_caps_and_keeps_raw_limits() -> Result<()> {
    let root = testing::repo_root();
    let opts = parse(&["--trainer", "island", "--seed", "1"])?;
    let experiment = Experiment::load(&root, &opts)?;
    let selected = parse(&["--profile", "no_tucker"])?.selected_decks(&root)?;
    let profile = serde_json::to_value(experiment.measure(&selected[0])?)?;
    let run = &profile["runs"][0];
    assert!(run.get("search_stats").is_none());
    assert_eq!(run["career_failed"], false);
    assert_eq!(run["five_status_limit"], json!([2737, 2245, 2200, 2000, 1400]));
    assert_eq!(run["five_status"][0], 2736);
    assert_eq!(run["five_status"][4], 1400);
    assert_eq!(run["cap_hits"], json!([true, false, false, false, true]));
    assert_eq!(profile["summary"]["cap_hit_rate"], json!([1.0, 0.0, 0.0, 0.0, 1.0]));
    Ok(())
}

#[test]
fn parallel_results_match_serial_runs_except_for_timing() -> Result<()> {
    let root = testing::repo_root();
    let sample = |threads: &str| -> Result<Value> {
        let opts = parse(&["--trainer", "random", "--runs", "3", "--threads", threads])?;
        let exp = Experiment::load(&root, &opts)?;
        let selected = parse(&["--profile", "tight_race"])?.selected_decks(&root)?;
        let mut profile = serde_json::to_value(exp.measure(&selected[0])?)?;
        let runs = profile["runs"].as_array_mut().context("缺少逐局记录")?;
        assert_eq!(runs.len(), 3);
        for (i, run) in runs.iter_mut().enumerate() {
            assert_eq!(run["seed"], 1 + i);
            run["elapsed_ms"].take();
        }
        profile["summary"]["elapsed_ms_mean"].take();
        Ok(profile)
    };
    assert_eq!(sample("1")?, sample("2")?);
    Ok(())
}

#[cfg(not(debug_assertions))]
#[test]
fn search_stats_round_trip_without_changing_non_timing_fields() -> Result<()> {
    let root = testing::repo_root();
    let opts = parse(&["--trainer", "search", "--search-n", "1", "--no-darc", "--search-stats"])?;
    let mut experiment = Experiment::load(&root, &opts)?;
    experiment.config.search.plan_coarse_n = 1;
    let mut decks = parse(&["--profile", "default_tucker"])?.selected_decks(&root)?;
    let deck = decks.pop().context("缺少默认档位")?;
    let mut observed = serde_json::to_value(experiment.one(&deck, 1)?)?;
    let _: Run = serde_json::from_value(observed.clone())?;
    let stats = observed
        .as_object_mut()
        .and_then(|row| row.remove("search_stats"))
        .context("缺少搜索统计")?;
    assert_eq!(stats["failed"], 0);
    assert_eq!(stats["planned"], stats["succeeded"]);
    assert!(stats["fine"]["calls"].as_u64().context("缺少精搜次数")? > 1);
    experiment.search_stats = false;
    let mut plain = serde_json::to_value(experiment.one(&deck, 1)?)?;
    observed["elapsed_ms"].take();
    plain["elapsed_ms"].take();
    assert_eq!(observed, plain);
    Ok(())
}
