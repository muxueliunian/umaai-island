use super::*;

fn merged_grades(taiwan: bool, ground: [u8; 2], distance: [u8; 4], min: u8) -> Result<Vec<i32>> {
    filtered_grades(taiwan, ground, distance, min, &[1; RACE_TABLE_LEN])
}

#[test]
fn server_membership_is_required_for_outfits_and_programs() -> Result<()> {
    for (taiwan, outfits, races) in [(false, 270, 1118), (true, 224, 1097)] {
        assert_eq!(calendar(taiwan)?.aptitudes.len(), outfits);
        let rows = programs(taiwan)?;
        assert_eq!(rows.len(), races);
        assert!(rows.windows(2).all(|pair| pair[0].id < pair[1].id));
        assert_eq!(aptitudes(taiwan, 100101)?, ([7, 1], [2, 5, 7, 7]));
        assert_eq!(aptitudes(taiwan, 102902)?, ([7, 7], [4, 7, 7, 3]));
        assert!(aptitudes(taiwan, 0).is_err());
        assert!(program(taiwan, 0).is_err());
    }
    assert_eq!(aptitudes(false, 113501)?, ([7, 1], [1, 1, 7, 7]));
    assert!(aptitudes(true, 113501).is_err());
    for id in [1169, 1170, 1171, 3101, 3102, 3118] {
        assert_eq!(program(false, id)?.id, id);
        assert!(program(true, id).is_err());
    }
    Ok(())
}

#[test]
fn dates_use_half_months_and_age_permissions_without_checking_fans() -> Result<()> {
    for taiwan in [false, true] {
        for (id, days, grade, fans, size, ground, distance) in [
            (633, &[20][..], 300, 350, 18, 0, 1),
            (623, &[23], 100, 1000, 18, 0, 1),
            (162, &[31], 100, 4500, 18, 0, 1),
            (77, &[45, 69], 100, 10000, 18, 0, 2),
            (1, &[52], 100, 12000, 16, 1, 1),
            (1031, &[17], 700, 350, 16, 0, 1),
        ] {
            let race = program(taiwan, id)?;
            let actual: Vec<_> = (0..=u8::MAX).filter(|&day| race.eligible_day(day)).collect();
            assert_eq!(actual, days, "赛事 {id}");
            assert_eq!((race.grade, race.need_fans, race.field_size), (grade, fans, size));
            assert_eq!((race.ground, race.distance), (ground, distance));
        }
        assert_eq!(program(taiwan, 1031)?.tier(), Some(4));
        assert_eq!(program(taiwan, 149)?.tier(), Some(4));
    }
    Ok(())
}

#[test]
fn debut_maiden_and_scenario_races_are_preserved_but_never_optional() -> Result<()> {
    for taiwan in [false, true] {
        for (id, grade, size) in [(298, 800, 9), (1069, 900, 9), (2901, 1000, 12)] {
            let race = program(taiwan, id)?;
            assert_eq!((race.grade, race.field_size, race.tier()), (grade, size, None));
            assert!(!(1..=78).any(|day| race.eligible_day(day)));
        }
        for first in [2001, 2101, 2201] {
            for id in first..=first + 40 {
                let race = program(taiwan, id)?;
                assert_eq!((race.grade, race.need_fans), (100, 0));
                assert!(!(1..=78).any(|day| race.eligible_day(day)));
            }
        }
        let merged = merged_grades(taiwan, [8; 2], [8; 4], 1)?;
        assert_eq!(merged.len(), 72);
        assert_eq!(merged[..13], [0; 13]);
        assert_eq!(merged[13], 3);
        assert_eq!(merged[71], 1);
    }
    Ok(())
}

#[test]
fn merge_requires_valid_scores_and_an_inclusive_cutoff() -> Result<()> {
    for invalid in [0, 9] {
        assert!(merged_grades(false, [7, invalid], [7; 4], 7).is_err());
        assert!(merged_grades(false, [7; 2], [7, invalid, 7, 7], 7).is_err());
        assert!(merged_grades(false, [7; 2], [7; 4], invalid).is_err());
    }
    let (ground, distance) = aptitudes(true, 102902)?;
    assert_eq!(merged_grades(true, ground, distance, 8)?, [0; 72]);
    assert_eq!(merged_grades(true, ground, distance, 7)?[13], 4);
    assert_eq!(merged_grades(true, ground, distance, 4)?[13], 3);
    Ok(())
}

// 日服主表按大祭生成口径逐格核对，每行依次为一个育成年内的 24 个半月。
const JP_GRADES: [[[i32; 24]; 3]; 8] = [
    [
        // 草地短距
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 4, 0, 3, 4, 4, 0, 2, 4, 4, 4],
        [4, 4, 0, 4, 2, 3, 0, 4, 0, 3, 0, 3, 3, 3, 4, 3, 2, 1, 4, 2, 4, 3, 4, 2],
        [4, 3, 0, 3, 3, 1, 4, 0, 2, 4, 0, 3, 3, 3, 4, 3, 2, 1, 4, 2, 1, 3, 4, 2],
    ],
    [
        // 草地英里
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 3, 3, 4, 3, 3, 2, 3, 1, 4],
        [3, 0, 3, 0, 2, 2, 1, 4, 1, 4, 1, 4, 3, 3, 3, 4, 2, 4, 2, 2, 0, 1, 3, 0],
        [3, 0, 3, 2, 3, 4, 2, 2, 1, 4, 1, 4, 4, 3, 3, 4, 3, 4, 2, 2, 1, 1, 3, 0],
    ],
    [
        // 草地中距
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 0, 4, 3, 4, 1],
        [3, 4, 0, 4, 2, 4, 1, 2, 2, 1, 3, 1, 3, 0, 3, 2, 2, 2, 2, 1, 1, 1, 3, 0],
        [2, 2, 2, 0, 2, 1, 4, 0, 3, 0, 3, 1, 3, 0, 3, 2, 2, 2, 2, 1, 1, 1, 3, 0],
    ],
    [
        // 草地长距
        [0; 24],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 4, 0, 0, 1, 2, 0, 2, 1],
        [4, 0, 0, 3, 0, 2, 0, 1, 0, 2, 0, 0, 0, 0, 4, 0, 4, 0, 0, 0, 2, 0, 2, 1],
    ],
    [
        // 泥地短距
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 0, 4, 0],
        [0, 0, 0, 0, 4, 0, 0, 4, 0, 0, 4, 0, 3, 0, 0, 3, 4, 4, 2, 4, 1, 4, 3, 4],
        [4, 3, 4, 0, 4, 4, 4, 3, 4, 4, 4, 0, 3, 0, 0, 3, 4, 4, 2, 4, 1, 4, 3, 4],
    ],
    [
        // 泥地英里
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 4, 0, 1],
        [0, 0, 0, 4, 0, 0, 3, 0, 4, 4, 0, 3, 3, 0, 3, 4, 4, 2, 1, 0, 1, 4, 1, 4],
        [4, 2, 0, 1, 0, 3, 3, 4, 1, 0, 0, 4, 3, 0, 3, 4, 4, 2, 1, 0, 1, 4, 1, 4],
    ],
    [
        // 泥地中距
        [0; 24],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 1, 3, 0, 0, 0, 3, 0, 4, 1, 0, 0, 1],
        [0, 0, 1, 0, 2, 2, 0, 0, 4, 3, 4, 1, 0, 3, 0, 0, 0, 3, 0, 4, 1, 0, 0, 1],
    ],
    [[0; 24]; 3], // 泥地长距
];

#[test]
fn all_eight_tables_match_both_masters_including_the_two_t69_differences() -> Result<()> {
    for taiwan in [false, true] {
        for (combo, years) in JP_GRADES.iter().enumerate() {
            let mut ground = [1; 2];
            let mut distance = [1; 4];
            ground[combo / 4] = 7;
            distance[combo % 4] = 7;
            let mut expected: Vec<_> = years.iter().flatten().copied().collect();
            if taiwan && combo < 2 {
                expected[68] = [4, 0][combo];
            }
            let actual = merged_grades(taiwan, ground, distance, 7)?;
            assert_eq!(actual, expected, "台服={taiwan}，场地和距离组合 {combo}");
        }
    }
    Ok(())
}
