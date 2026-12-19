use super::*;

fn run(seed: u64, score: i32, failed: bool) -> Run {
    Run {
        seed,
        official_score: score,
        skill_pt: score,
        five_status: [score; 5],
        five_status_limit: None,
        cap_hits: [!failed; 5],
        career_failed: failed,
        periods_passed: if failed { 1 } else { 5 },
        elapsed_ms: 0.25,
        search_stats: None,
    }
}

fn sample(rows: &[(u64, i32, bool)]) -> Samples {
    Samples {
        profiles: vec![Sample {
            profile: "test".into(),
            uma_id: 100101,
            cards: [302424, 302464, 302484, 302564, 302574, 302644],
            runs: rows
                .iter()
                .map(|&(seed, score, failed)| run(seed, score, failed))
                .collect(),
        }],
    }
}

#[test]
fn summary_includes_early_failures_and_interpolates_quantiles() -> Result<()> {
    let summary = Summary::of(&[run(1, 100, false), run(2, 10, true)])?;
    assert_eq!(summary.mean, 55.0);
    assert_eq!(summary.se, Some(45.0));
    assert_eq!(summary.p50, 55.0);
    assert_eq!(summary.p90, 91.0);
    assert_eq!(summary.five_status_mean, [55.0; 5]);
    assert_eq!(summary.cap_hit_rate, [0.5; 5]);
    assert_eq!(summary.skill_pt_mean, 55.0);
    assert_eq!(summary.period_pass_rate, 0.6);
    assert_eq!(summary.failure_rate, 0.5);
    assert_eq!(summary.elapsed_ms_mean, 0.25);
    assert!(Summary::of(&[]).is_err());
    Ok(())
}

#[test]
fn paired_estimates_follow_seeds_and_use_signed_differences() -> Result<()> {
    let base = sample(&[(1, 10, true), (2, 20, false), (3, 30, false)]);
    let candidate = sample(&[(3, 30, false), (1, 15, false), (2, 18, false)]);
    let paired = paired(base, candidate, false)?;
    let row = &paired["test"];
    assert_eq!((row.wins, row.ties, row.losses), (1, 1, 1));
    assert_eq!(row.delta, 1.0);
    let error = (26.0_f64 / 6.0).sqrt();
    assert_eq!(row.se, Some(error));
    assert_eq!(row.z, Some(1.0 / error));
    assert_eq!(row.failure_rate_delta, -1.0 / 3.0);
    Ok(())
}

#[test]
fn zero_variance_and_singletons_have_no_z() -> Result<()> {
    for count in 1..=2 {
        let a = sample(&[(1, 10, false), (2, 20, false)][..count]);
        let b = sample(&[(1, 11, false), (2, 21, false)][..count]);
        let rows = paired(a, b, false)?;
        assert_eq!(rows["test"].se, (count > 1).then_some(0.0));
        assert_eq!(rows["test"].z, None);
        assert!(serde_json::to_value(rows)?["test"]["z"].is_null());
    }
    assert!(estimate(&[f64::NAN]).is_err());
    assert!(estimate(&[f64::MAX, f64::MAX]).is_err());
    Ok(())
}

#[test]
fn incomplete_or_ambiguous_pairs_are_rejected() {
    let paired = |a, b| paired(a, b, false);
    let standard = || sample(&[(1, 10, false), (2, 20, false)]);
    assert!(paired(sample(&[]), sample(&[])).is_err());
    assert!(paired(standard(), sample(&[(1, 10, false)])).is_err());
    assert!(paired(standard(), sample(&[(1, 10, false), (3, 20, false)])).is_err());
    let duplicate = || sample(&[(1, 10, false), (1, 20, false)]);
    assert!(paired(duplicate(), standard()).is_err());
    assert!(paired(standard(), duplicate()).is_err());
    let mut missing = standard();
    missing.profiles.clear();
    assert!(paired(missing, standard()).is_err());
    let mut repeated = standard();
    repeated.profiles.extend(standard().profiles);
    assert!(paired(repeated, standard()).is_err());
    let mut renamed = standard();
    renamed.profiles[0].profile = "other".into();
    assert!(paired(standard(), renamed).is_err());
    let mut changed = standard();
    changed.profiles[0].cards.swap(1, 2);
    assert!(paired(standard(), changed).is_err());
    let mut invalid = standard();
    invalid.profiles[0].runs[0].elapsed_ms = f64::INFINITY;
    assert!(paired(standard(), invalid).is_err());
}

#[test]
fn common_seeds_are_intersected_per_profile_before_statistics() -> Result<()> {
    let mut base = sample(&[(1, 10, true), (2, 20, false), (3, 30, false), (5, 100, true)]);
    let mut other = sample(&[(7, 40, true)]);
    other.profiles[0].profile = "another".into();
    base.profiles.extend(other.profiles);
    let mut candidate = sample(&[(7, 50, false), (8, 35, true)]);
    candidate.profiles[0].profile = "another".into();
    candidate.profiles.extend(
        sample(&[
            (0, 100, false),
            (3, 30, false),
            (1, 15, false),
            (2, 18, false),
            (4, 0, false),
        ])
        .profiles,
    );
    let rows = paired(base, candidate, true)?;
    let row = &rows["test"];
    assert_eq!((row.pairs, row.wins, row.ties, row.losses), (3, 1, 1, 1));
    assert_eq!(row.delta, 1.0);
    let error = (26.0_f64 / 6.0).sqrt();
    assert_eq!(row.se, Some(error));
    assert_eq!(row.z, Some(1.0 / error));
    assert_eq!(row.failure_rate_delta, -1.0 / 3.0);
    let other = &rows["another"];
    assert_eq!((other.pairs, other.delta, other.se, other.z), (1, 10.0, None, None));
    assert_eq!(other.failure_rate_delta, -1.0);
    Ok(())
}

#[test]
fn common_seeds_still_require_valid_runs_matching_decks_and_nonempty_pairs() {
    let base = || sample(&[(1, 100, false)]);
    let rejected = |candidate| paired(base(), candidate, true).is_err();
    assert!(rejected(sample(&[(2, 100, false)])));
    assert!(rejected(sample(&[(1, 0, false), (2, 0, false), (2, 0, false)])));
    let mut invalid = sample(&[(1, 0, false), (2, 0, false)]);
    invalid.profiles[0].runs[1].periods_passed = 6;
    assert!(rejected(invalid));
    let mut outfit = base();
    outfit.profiles[0].uma_id += 1;
    assert!(rejected(outfit));
    let mut deck = base();
    deck.profiles[0].cards.swap(0, 1);
    assert!(rejected(deck));
    let mut extra = base();
    extra.profiles.extend(base().profiles);
    extra.profiles[1].profile = "extra".into();
    assert!(rejected(extra));
}

#[test]
fn compare_accepts_the_flag_once_and_requires_two_paths() -> Result<()> {
    let flag = "--common-seeds";
    let strict = ["a", "b"].map(String::from);
    assert_eq!(compare_args(&strict)?, ("a", "b", false));
    for args in [[flag, "a", "b"], ["a", flag, "b"], ["a", "b", flag]] {
        assert_eq!(compare_args(&args.map(String::from))?, ("a", "b", true));
    }
    for args in [
        &[flag, "a"][..],
        &["a", "b", "c"],
        &["a", "b", flag, flag],
        &["--other", "b"],
    ] {
        assert!(compare_args(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>()).is_err());
    }
    Ok(())
}
