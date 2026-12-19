use island_core::testing;

use super::*;

#[test]
fn diagnostics_reject_ambiguous_options() {
    for args in [
        &["--stage", "review"][..],
        &["--turn", "0"],
        &["--turn", "79"],
        &["--search-n", "0"],
        &["--repeat", "0"],
        &["--seed", "1", "--seed", "1"],
        &["--out", "--turn"],
        &["--darc"],
        &["--max-preview-allocs", "0"],
    ] {
        let args: Vec<_> = args.iter().map(|s| s.to_string()).collect();
        assert!(Options::parse("profile-root", &args).is_err(), "{args:?}");
    }
    assert!(Options::parse("profile-stages", &["--search-n", "32"].map(String::from)).is_err());
    assert!(Options::parse("profile-allocs", &["--repeat", "2"].map(String::from)).is_err());
}

#[test]
fn planning_root_precedes_training_and_is_unavailable_on_other_days() -> Result<()> {
    let mut opts = Options::parse("profile-root", &["--turn", "3", "--stage", "plan"].map(String::from))?;
    let fixture = Fixture::load(&testing::repo_root(), &opts.profile, opts.search_n)?;
    let plan = FixedRoot::reach(fixture.game.clone(), fixture.config.clone(), &opts)?;
    assert!(plan.actions.iter().all(|a| matches!(a, Action::Plan(_))));
    opts.turn = 4;
    assert!(FixedRoot::reach(fixture.game.clone(), fixture.config.clone(), &opts).is_err());
    opts.turn = 3;
    opts.stage = Stage::Train;
    let train = FixedRoot::reach(fixture.game, fixture.config, &opts)?;
    let mut game = plan.game;
    let hand = IslandTrainer::new(plan.config);
    game.run_stage(&hand, &mut StdRng::seed_from_u64(plan.seed))?;
    assert!(game.next());
    assert_eq!(game, train.game);
    assert_eq!(train.actions, game.list_actions()?);
    Ok(())
}
