use super::*;

fn target(program: u32, max_rank: u16, determine_race: u8, flag: u32, order: u8) -> Target {
    Target {
        program,
        max_rank,
        determine_race,
        flag,
        order,
    }
}

#[test]
fn full_costume_and_turn_are_checked_even_for_ura() -> Result<()> {
    assert!(targets(false, 1001, 12).is_err());
    assert!(targets(false, 100199, 74).is_err());
    assert!(targets(true, 113202, 31).is_err());
    assert!(deadline(true, 113202, 24).is_err());
    assert!(targets(false, 100101, 0).is_err());
    assert!(deadline(false, 100101, 79).is_err());
    for tw in [false, true] {
        assert_eq!(targets(tw, 100101, 12)?, [target(1069, 0, 0, 0, 1)]);
        assert_eq!(targets(tw, 100101, 27)?, [target(181, 5, 0, 0, 2)]);
        assert_eq!(targets(tw, 104601, 31)?, [target(163, 0, 0, 0, 3)]);
        assert!(targets(tw, 109001, 20)?.is_empty());
        assert!(targets(tw, 102902, 73)?.is_empty());
    }
    Ok(())
}

#[test]
fn conditional_routes_keep_program_rank_and_flag_together() -> Result<()> {
    for uma in [113201, 113202] {
        assert_eq!(
            targets(false, uma, 31)?,
            [target(162, 5, 1, 0, 3), target(205, 1, 2, 113201, 3)]
        );
        assert_eq!(targets(false, uma, 44)?, [target(167, 3, 1, 0, 5)]);
        assert_eq!(targets(false, uma, 45)?, [target(1166, 3, 2, 113202, 5)]);
    }
    assert_eq!(
        targets(false, 113501, 44)?,
        [target(168, 3, 1, 0, 5), target(76, 2, 2, 113501, 5)]
    );
    assert!(targets(false, 113501, 45)?.is_empty());
    assert_eq!(targets(true, 107901, 54)?, [target(1123, 1, 4, 107901, 8)]);
    assert_eq!(targets(false, 109201, 59)?, [target(73, 3, 7, 109201, 8)]);
    assert_eq!(targets(false, 109201, 60)?, [target(74, 1, 0, 0, 9)]);
    Ok(())
}

#[test]
fn groups_expand_to_real_programs_on_their_own_dates() -> Result<()> {
    for tw in [false, true] {
        let programs = [1025, 1111, 1114, 1117];
        assert_eq!(targets(tw, 105201, 69)?, programs.map(|p| target(p, 1, 0, 0, 8)));
        assert_eq!(targets(tw, 108101, 69)?, programs.map(|p| target(p, 1, 3, 108101, 10)));
        assert!(targets(tw, 108101, 70)?.is_empty());
        assert_eq!(targets(tw, 108101, 71)?, [target(80, 1, 3, 108102, 10)]);
    }
    Ok(())
}

#[test]
fn ura_order_follows_each_characters_route() -> Result<()> {
    for tw in [false, true] {
        for (uma, first) in [(100101, 8), (102902, 11), (106301, 15)] {
            for (day, start, offset) in [(74, 2001, 0), (76, 2101, 1), (78, 2201, 2)] {
                let races = targets(tw, uma, day)?;
                assert_eq!(races.len(), 41);
                for (race, program) in races.iter().zip(start..) {
                    assert_eq!(*race, target(program, 1, 0, 0, first + offset));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn deadlines_keep_fans_grade_rank_count_and_unknown_conditions_distinct() -> Result<()> {
    for tw in [false, true] {
        assert_eq!(deadline(tw, 109001, 22)?, None);
        assert_eq!(deadline(tw, 109001, 23)?, Some(Deadline::Fans(3000)));
        assert_eq!(deadline(tw, 109001, 24)?, None);
        for uma in [106701, 106702, 106703] {
            assert_eq!(deadline(tw, uma, 30)?, None);
        }
        for (uma, day, grade, max_rank, count) in [
            (100601, 60, 100, 3, 2),
            (101901, 60, 100, 3, 3),
            (104601, 25, 700, 1, 2),
        ] {
            assert_eq!(
                deadline(tw, uma, day)?,
                Some(Deadline::Races { grade, max_rank, count })
            );
        }
        assert_eq!(targets(tw, 109301, 42)?, [target(75, 1, 5, 109301, 7)]);
        assert_eq!(deadline(tw, 109301, 42)?, Some(Deadline::Special));
    }
    assert_eq!(deadline(false, 107501, 57)?, Some(Deadline::Special));
    Ok(())
}
