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
    let paired = paired(base, candidate)?;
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
        let rows = paired(a, b)?;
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
