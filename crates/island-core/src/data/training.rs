//! 按设施的完整状态、指令和友情设施数查询岛训练、岛合宿与人员效果。

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use super::{Facilities, check_ids};

const NORMAL: [u16; 5] = [101, 105, 102, 103, 106];
const TARGETS: [u16; 7] = [1, 2, 3, 4, 5, 30, 10];

// 状态末两位包含等级和路线。加载顺序和查询下标共用同一份合法后缀，首行是未建设状态。
const OUTDOOR_SUFFIXES: [u16; 9] = [0, 10, 20, 31, 32, 41, 42, 51, 52];
const HOUSE_SUFFIXES: [u16; 4] = [0, 10, 20, 30];
const OUTDOOR_INDEX: [u8; 100] = row_index(&OUTDOOR_SUFFIXES);
const HOUSE_INDEX: [u8; 100] = row_index(&HOUSE_SUFFIXES);

const fn row_index(suffixes: &[u16]) -> [u8; 100] {
    let mut index = [u8::MAX; 100];
    let mut row = 0;
    while row < suffixes.len() {
        index[suffixes[row] as usize] = row as u8;
        row += 1;
    }
    index
}

fn state_row<'a, T>(rows: &'a [T], initial: u16, state: u16, index: &[u8; 100]) -> Option<&'a T> {
    // 从本槽初态相减会排除其他槽位，未登记的后缀由行数组的边界检查拒绝。
    let suffix = state.checked_sub(initial)?;
    let row = index.get(usize::from(suffix))?;
    rows.get(usize::from(*row))
}

// 类别 375 的岛训练效果文案指定的目标，亦为对应合宿指令无设施时的非零收益项。
const ISLAND_TARGETS: [&[usize]; 5] = [&[0, 2, 5], &[1, 3, 5], &[1, 2, 5], &[0, 2, 3, 5], &[0, 4, 5]];

/// 按完整设施状态索引的效果和按建设条件区分的训练基础值。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Tables")]
pub struct Training {
    outdoor: [[Outdoor; OUTDOOR_SUFFIXES.len()]; 5],
    houses: [House; HOUSE_SUFFIXES.len()],
    island: [i32; 7],
    camp: [[[i32; 7]; 2]; 5],
    wisdom_failure: i32,
}

/// 当前指令适用的效果。数组前六项依次为速、耐、力、根、智、技能 Pt。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrainingEffects {
    /// 岛训练或岛合宿成功的基础值，最后一项为体力变化。普通训练返回全零。
    pub base: [i32; 7],
    /// 各已建设施提供的基础加成，未计入 `base`。
    pub bonus: [i32; 6],
    /// 各项上层加成的百分数。岛训练包含海之家的多设施友情加成。
    pub upper: [i32; 6],
    /// 岛训练或岛合宿每位触发友情训练的人员提供的加成百分数。
    pub friendship_percent: i32,
    /// 按速、耐、力、根、智卡类型排列的当前时期擅长率增量。
    pub specialty: [i32; 5],
    /// 海之家提供的支援卡出现率增量。
    pub appearance: i32,
    /// 海之家与当前合宿指令合计的灵感发生率提升百分数。
    pub hint_percent: i32,
    /// 当前合宿指令是否让所有非友人、非团体支援卡发生灵感事件。
    pub all_hints: bool,
    /// 是否发动当前合宿指令中已发生的全部灵感效果。
    pub collect_all: bool,
    /// 失败行记录的体力变化，无相应行时为零。
    pub failure_vitality: i32,
    /// 海之家对非目标赛发展 Pt 的加成百分数。
    pub race_percent: i32,
}

impl Training {
    /// 按速、耐、力、根、智、海之家的当前状态查询。普通指令仅提供人员和非目标赛效果。
    /// 接受五项普通指令、3101、3601–3605。状态与槽位不符、指令未知或友情设施超过六种时报错。
    pub fn effects(&self, states: &[u16; 6], command: u16, friendship_facilities: usize) -> Result<TrainingEffects> {
        ensure!(friendship_facilities <= 6, "友情设施数越界 {friendship_facilities}");
        let house = state_row(&self.houses, Facilities::INITIAL[5], states[5], &HOUSE_INDEX)
            .with_context(|| format!("未知海之家状态 {}", states[5]))?;
        let mut result = TrainingEffects {
            appearance: house.appearance,
            hint_percent: house.hint_percent,
            race_percent: house.race_percent,
            ..Default::default()
        };
        let camp = match command {
            3101 => {
                result.base = self.island;
                result
                    .upper
                    .fill(house.island_percent + house.multi[friendship_facilities]);
                None
            }
            3601..=3605 => {
                let slot = usize::from(command - 3601);
                let built = states[slot] != Facilities::INITIAL[slot];
                result.base = self.camp[slot][usize::from(built)];
                if command == 3605 {
                    result.failure_vitality = self.wisdom_failure;
                }
                Some(slot)
            }
            id if NORMAL.contains(&id) => None,
            _ => bail!("未知训练指令 {command}"),
        };
        let island_or_camp = command == 3101 || camp.is_some();
        if island_or_camp {
            result.bonus[5] = house.skill;
            result.friendship_percent = house.friendship_percent;
        }
        for (slot, by_state) in self.outdoor.iter().enumerate() {
            let state = states[slot];
            let row = state_row(by_state, Facilities::INITIAL[slot], state, &OUTDOOR_INDEX)
                .with_context(|| format!("第 {} 项训练的设施状态 {state} 无效", slot + 1))?;
            result.specialty[slot] = row.specialty[usize::from(camp.is_some())];
            if island_or_camp {
                for (amount, extra) in result.bonus.iter_mut().zip(row.bonus) {
                    *amount += extra;
                }
            }
            if command == 3101 {
                for &target in ISLAND_TARGETS[slot] {
                    result.upper[target] += row.island_percent;
                }
            } else if camp == Some(slot) {
                result.upper.fill(row.camp_percent);
                result.hint_percent += row.hint_percent;
                result.all_hints = row.all_hints;
                result.collect_all = row.collect_all;
            }
        }
        Ok(result)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tables {
    facility_effect: Vec<FacilityRow>,
    shima_effect: Vec<ShimaRow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FacilityRow {
    id: u16,
    facility_id: u16,
    state_id: u16,
    effect_type: u16,
    effect_value_1: u16,
    effect_value_2: u16,
    effect_value_3: u16,
    effect_value_4: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShimaRow {
    id: u16,
    command_id: u16,
    result_state: u8,
    target_type: u16,
    effect_value: i16,
    required_facility_id: u16,
}

// 键依次为完整状态、效果类型、时期和目标。按业务键取出，表内行号仅用于完整性检查。
struct FacilityRows(BTreeMap<(u16, u16, u16, u16), u16>);

impl FacilityRows {
    fn new(rows: Vec<FacilityRow>) -> Result<Self> {
        check_ids("facility_effect", rows.iter().map(|row| row.id), 403)?;
        let mut values = BTreeMap::new();
        for row in rows {
            let key = (row.state_id, row.effect_type, row.effect_value_1, row.effect_value_3);
            ensure!(
                row.facility_id == row.state_id / 100 && row.effect_value_4 == 0,
                "facility_effect 第 {} 行设施或附加参数不符",
                row.id
            );
            ensure!(
                values.insert(key, row.effect_value_2).is_none(),
                "facility_effect 重复效果 {key:?}"
            );
        }
        Ok(Self(values))
    }

    fn take(&mut self, state: u16, kind: u16, period: u16, target: u16) -> Result<i32> {
        let key = (state, kind, period, target);
        let value = self
            .0
            .remove(&key)
            .with_context(|| format!("facility_effect 缺少 {key:?}"))?;
        ensure!(
            (value == 0) == matches!(kind, 101 | 102),
            "facility_effect {key:?} 参数 {value} 无效"
        );
        // 0/1、2/3 各自成对，9 是跨时期的单条效果。
        if period != 9 {
            ensure!(
                self.0.remove(&(state, kind, period + 1, target)) == Some(value),
                "facility_effect {key:?} 缺少配对时期或数值不一致"
            );
        }
        Ok(i32::from(value))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Outdoor {
    bonus: [i32; 6],
    island_percent: i32,
    camp_percent: i32,
    specialty: [i32; 2],
    hint_percent: i32,
    all_hints: bool,
    collect_all: bool,
}

impl Outdoor {
    fn read(rows: &mut FacilityRows, slot: usize, state: u16) -> Result<Self> {
        let command = 3500 + state / 100;
        let level = state / 10 % 10;
        let route = state % 10;
        let mut row = Self::default();
        // 1 的目标为五维或技能 Pt，2 的目标为岛训练（0）或对应的合宿指令。
        row.bonus[slot] = rows.take(state, 1, 9, TARGETS[slot])?;
        if level == 5 {
            let secondary = [2, 3, 1, 2, 0][slot];
            row.bonus[secondary] = rows.take(state, 1, 9, TARGETS[secondary])?;
        }
        if level >= 4 || (level == 3 && route == 1) {
            row.bonus[5] = rows.take(state, 1, 9, 30)?;
        }
        if level >= 2 {
            row.island_percent = rows.take(state, 2, 0, 0)?;
        }
        row.camp_percent = rows.take(state, 2, 2, command)?;
        // 201 按支援卡的擅长普通指令索引，合宿行本身就是当期增量。
        if route == 1 {
            row.specialty[0] = rows.take(state, 201, 0, NORMAL[slot])?;
        }
        if level >= 3 {
            row.specialty[1] = rows.take(state, 201, 2, NORMAL[slot])?;
        }
        if route == 2 {
            if level == 3 {
                row.hint_percent = rows.take(state, 204, 2, command)?;
            } else {
                rows.take(state, 101, 2, command)?;
                row.all_hints = true;
                if level == 5 {
                    rows.take(state, 102, 2, command)?;
                    row.collect_all = true;
                }
            }
        }
        Ok(row)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct House {
    skill: i32,
    island_percent: i32,
    friendship_percent: i32,
    multi: [i32; 7],
    appearance: i32,
    hint_percent: i32,
    race_percent: i32,
}

impl House {
    fn read(rows: &mut FacilityRows, state: u16) -> Result<Self> {
        // 103 按友情人数，每 100 单位为 1%。104 按同时发生友情的设施种数查百分数。
        let friendship = rows.take(state, 103, 9, 0)?;
        ensure!(friendship % 100 == 0, "海之家 {state} 友情效果并非整数百分数");
        let mut multi = [0; 7];
        for count in 2..=6 {
            multi[usize::from(count)] = rows.take(state, 104, 0, count)?;
        }
        Ok(Self {
            skill: rows.take(state, 1, 9, 30)?,
            island_percent: rows.take(state, 2, 0, 0)?,
            friendship_percent: friendship / 100,
            multi,
            appearance: rows.take(state, 205, 9, 0)?,
            hint_percent: if state >= 10620 {
                rows.take(state, 204, 9, 0)?
            } else {
                0
            },
            race_percent: if state == 10630 {
                rows.take(state, 206, 9, 1)?
            } else {
                0
            },
        })
    }
}

impl TryFrom<Tables> for Training {
    type Error = anyhow::Error;

    fn try_from(tables: Tables) -> Result<Self> {
        let mut rows = FacilityRows::new(tables.facility_effect)?;
        let mut outdoor = std::array::from_fn(|_| std::array::from_fn(|_| Outdoor::default()));
        for (slot, by_state) in outdoor.iter_mut().enumerate() {
            let initial = Facilities::INITIAL[slot];
            for (row, suffix) in by_state.iter_mut().zip(OUTDOOR_SUFFIXES).skip(1) {
                *row = Outdoor::read(&mut rows, slot, initial + suffix)?;
            }
        }
        let mut houses = std::array::from_fn(|_| House::default());
        for (row, suffix) in houses.iter_mut().zip(HOUSE_SUFFIXES).skip(1) {
            *row = House::read(&mut rows, Facilities::INITIAL[5] + suffix)?;
        }
        ensure!(rows.0.is_empty(), "facility_effect 存在未识别的效果");

        let mut shima = ShimaRows::new(tables.shima_effect)?;
        let island = shima.success(3101, 0, &[0, 1, 2, 3, 4, 5])?;
        let mut camp = [[[0; 7]; 2]; 5];
        for (slot, pair) in camp.iter_mut().enumerate() {
            let facility = Facilities::INITIAL[slot] / 100;
            let command = 3500 + facility;
            // 条件行是一套完整的替换值。未建设时已有的项目在两套行中取值相同。
            pair[0] = shima.success(command, 0, ISLAND_TARGETS[slot])?;
            pair[1] = shima.success(command, facility, &[0, 1, 2, 3, 4, 5])?;
            for (base, built) in pair[0].iter().zip(pair[1]) {
                ensure!(*base == 0 || *base == built, "shima_effect {command} 两档基础值不一致");
            }
        }
        let wisdom_failure = shima
            .0
            .remove(&(3605, 1, 10, 0))
            .context("shima_effect 缺少智力失败体力行")?;
        ensure!(
            wisdom_failure == camp[4][0][6] && shima.0.is_empty(),
            "shima_effect 智力失败体力不符或存在多余行"
        );
        Ok(Self {
            outdoor,
            houses,
            island,
            camp,
            wisdom_failure,
        })
    }
}

struct ShimaRows(BTreeMap<(u16, u8, u16, u16), i32>);

impl ShimaRows {
    fn new(rows: Vec<ShimaRow>) -> Result<Self> {
        // 两服主表行号都是 1–29、31–65，30 留空。
        check_ids("shima_effect", rows.iter().map(|row| row.id).chain([30]), 65)?;
        let mut values = BTreeMap::new();
        for row in rows {
            let key = (
                row.command_id,
                row.result_state,
                row.target_type,
                row.required_facility_id,
            );
            ensure!(
                values.insert(key, i32::from(row.effect_value)).is_none(),
                "shima_effect 重复记录 {key:?}"
            );
        }
        Ok(Self(values))
    }

    fn success(&mut self, command: u16, facility: u16, targets: &[usize]) -> Result<[i32; 7]> {
        let mut base = [0; 7];
        for index in targets.iter().copied().chain([6]) {
            let key = (command, 2, TARGETS[index], facility);
            let amount = self
                .0
                .remove(&key)
                .with_context(|| format!("shima_effect 缺少 {key:?}"))?;
            let valid = match (index, command) {
                (6, 3101) => amount == 0,
                (6, 3601..=3604) => amount < 0,
                _ => amount > 0,
            };
            ensure!(valid, "shima_effect {key:?} 数值 {amount} 无效");
            base[index] = amount;
        }
        Ok(base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IslandData, testing};

    #[test]
    fn state_lookup_matches_full_ids_in_every_slot() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        for (slot, initial) in Facilities::INITIAL.into_iter().enumerate() {
            for state in 0..=u16::MAX {
                let suffix = state % 100;
                let (found, valid) = if slot == 5 {
                    (
                        state_row(&HOUSE_SUFFIXES, initial, state, &HOUSE_INDEX),
                        matches!(suffix, 0 | 10 | 20 | 30),
                    )
                } else {
                    (
                        state_row(&OUTDOOR_SUFFIXES, initial, state, &OUTDOOR_INDEX),
                        matches!(suffix, 0 | 10 | 20 | 31 | 32 | 41 | 42 | 51 | 52),
                    )
                };
                let expected = (state / 100 == initial / 100 && valid).then_some(suffix);
                assert_eq!(found.copied(), expected, "slot={slot}, state={state}");
                if expected.is_some() {
                    let mut states = Facilities::INITIAL;
                    states[slot] = state;
                    let effects = data.effects(&states, 101, 0)?;
                    if slot == 5 {
                        assert_eq!(effects.appearance > 0, suffix != 0);
                    } else {
                        assert_eq!(effects.specialty[slot] > 0, suffix % 10 == 1);
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn effects_report_the_first_invalid_input_in_query_order() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let mut states = [10210, 10230, 0, u16::MAX, 10510, 10631];
        let error = |states: &[u16; 6], command, count| data.effects(states, command, count).unwrap_err().to_string();
        assert_eq!(error(&states, 3606, 7), "友情设施数越界 7");
        assert_eq!(error(&states, 3606, 0), "未知海之家状态 10631");
        states[5] = 10630;
        assert_eq!(error(&states, 3606, 0), "未知训练指令 3606");
        assert_eq!(error(&states, 3605, 0), "第 1 项训练的设施状态 10210 无效");
        states[0] = 10110;
        assert_eq!(error(&states, 101, 0), "第 2 项训练的设施状态 10230 无效");
        Ok(())
    }

    #[test]
    fn island_uses_current_states_and_friendship_facility_count() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let table = &data;
        let t49 = [10142, 10231, 10320, 10420, 10510, 10630];
        let t66 = [10152, 10241, 10331, 10431, 10510, 10630];
        let first = table.effects(&t49, 3101, 2)?;
        assert_eq!(first.upper[5], 70);
        assert_eq!(46 * first.upper[5] / 100, 32);
        let later = table.effects(&t66, 3101, 3)?;
        assert_eq!(later.base, [8, 6, 4, 4, 10, 7, 0]);
        assert_eq!(later.bonus, [3, 5, 4, 3, 1, 5]);
        assert_eq!(later.upper, [105, 105, 115, 105, 80, 130]);
        assert_eq!(61 * later.upper[5] / 100, 79);
        assert_eq!(later.friendship_percent, 5);
        assert_eq!(later.specialty, [0, 50, 20, 20, 0]);
        assert_eq!(
            (later.appearance, later.hint_percent, later.race_percent),
            (20, 200, 200)
        );
        assert!(!later.all_hints && !later.collect_all);
        let ordinary = table.effects(&t66, 105, 0)?;
        assert_eq!(ordinary.specialty, later.specialty);
        assert_eq!(
            (ordinary.base, ordinary.bonus, ordinary.upper),
            ([0; 7], [0; 6], [0; 6])
        );
        assert_eq!(ordinary.friendship_percent, 0);
        Ok(())
    }

    #[test]
    fn specialty_uses_one_period_and_skilled_hints_only_apply_in_camp() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        for (level, normal, camp, skilled) in [(3, 20, 60, 20), (4, 50, 80, 30), (5, 80, 100, 50)] {
            let mut states = Facilities::INITIAL;
            states[0] = 10101 + 10 * level;
            states[1] = 10202 + 10 * level;
            for command in [101, 3101] {
                let effects = data.effects(&states, command, 0)?;
                assert_eq!(effects.specialty, [normal, 0, 0, 0, 0]);
                assert!(!effects.all_hints && !effects.collect_all);
            }
            for command in 3601..=3605 {
                let effects = data.effects(&states, command, 0)?;
                assert_eq!(effects.specialty, [camp, skilled, 0, 0, 0]);
                assert_eq!(effects.all_hints, command == 3602 && level >= 4);
                assert_eq!(effects.collect_all, command == 3602 && level == 5);
            }
        }
        Ok(())
    }

    #[test]
    fn camp_replaces_base_and_only_reads_its_own_hint_effects() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let table = &data;
        let empty = table.effects(&Facilities::INITIAL, 3601, 0)?;
        assert_eq!(empty.base, [14, 0, 1, 0, 0, 8, -15]);
        assert_eq!(empty.bonus, [0; 6]);
        let states = [10152, 10232, 10342, 10451, 10500, 10620];
        let speed = table.effects(&states, 3601, 2)?;
        assert_eq!(speed.base, [14, 1, 1, 1, 1, 8, -15]);
        assert_eq!(speed.upper, [25; 6]);
        assert_eq!(speed.specialty, [50, 20, 30, 100, 0]);
        assert_eq!((speed.friendship_percent, speed.hint_percent), (5, 100));
        assert!(speed.all_hints && speed.collect_all);
        let stamina = table.effects(&states, 3602, 0)?;
        assert_eq!(stamina.hint_percent, 300);
        assert!(!stamina.all_hints && !stamina.collect_all);
        let power = table.effects(&states, 3603, 0)?;
        assert!(power.all_hints && !power.collect_all);
        let wisdom = table.effects(&states, 3605, 0)?;
        assert_eq!(wisdom.base, [7, 0, 0, 0, 12, 16, 5]);
        assert_eq!(wisdom.failure_vitality, 5);
        assert_eq!(wisdom.upper, [0; 6]);
        assert!(table.effects(&states, 3606, 0).is_err());
        assert!(table.effects(&states, 3101, 7).is_err());
        let mut swapped = states;
        swapped.swap(0, 1);
        assert!(table.effects(&swapped, 101, 0).is_err());
        Ok(())
    }

    #[test]
    fn rejects_malformed_effects_and_inconsistent_pairs() -> Result<()> {
        let rows = crate::data::assets()?["training"].take();
        for (table, id, key, value) in [
            ("facility_effect", 3, "effect_value_2", 6),
            ("facility_effect", 1, "effect_value_3", 30),
            ("facility_effect", 1, "state_id", 10100),
            ("facility_effect", 356, "effect_value_2", 550),
            ("shima_effect", 31, "id", 30),
            ("shima_effect", 31, "required_facility_id", 102),
            ("shima_effect", 45, "effect_value", 28),
            ("shima_effect", 1, "unknown", 1),
        ] {
            let mut bad = rows.clone();
            let row = bad[table]
                .as_array_mut()
                .context("需要效果行数组")?
                .iter_mut()
                .find(|row| row["id"] == id)
                .context("缺少待修改的行")?;
            row[key] = value.into();
            assert!(serde_json::from_value::<Training>(bad).is_err(), "{table} {id} {key}");
        }
        Ok(())
    }
}
