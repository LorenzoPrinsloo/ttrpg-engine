use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::bags::{Bag, BagError};
use crate::encounters::Encounter;
use crate::modules::config::range::RowRange;
use crate::modules::ratchets::{
    Check, CheckRow, Payoff, Ratchet, RatchetError, Thresholds, Trigger, Uses,
};
use crate::modules::tables::{Table, TableError};
// A bag, from `tables/bags/<name>.toml`. Ratios are fractions of the whole
// bag and have to add up to 1.0.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BagFile {
    #[serde(default)]
    pub unique: bool,
    pub items: Vec<ItemEntry>,
}

impl TryFrom<BagFile> for Bag<Encounter> {
    type Error = BagError;

    fn try_from(file: BagFile) -> Result<Self, Self::Error> {
        let BagFile { unique, items } = file;
        let entries = items.iter().map(|item| {
            let encounter = Encounter::markup(item.text.strip_suffix('\n').unwrap_or(&item.text));
            (encounter, (item.ratio, item.remaining))
        });

        let item_ratios: HashMap<_, _> = entries
            .clone()
            .map(|(encounter, (ratio, _))| (encounter, ratio))
            .collect();

        // The full bag is what a config file gets, and it supplies the count
        // for any entry whose `remaining` is left out.
        let full = Self::try_new(item_ratios.clone(), None, unique)?;
        if items.iter().all(|item| item.remaining.is_none()) {
            return Ok(full);
        }

        let items_remaining: HashMap<_, _> = entries
            .map(|(encounter, (_, remaining))| {
                let left = remaining.unwrap_or_else(|| {
                    full.items.iter().filter(|held| **held == encounter).count()
                });
                (encounter, left)
            })
            .collect();

        Self::try_new(item_ratios, Some(items_remaining), unique)
    }
}

impl From<Bag<Encounter>> for BagFile {
    fn from(bag: Bag<Encounter>) -> Self {
        let Bag {
            items,
            distributions,
            unique,
        } = bag;
        // HashMap order changes from run to run; sorted, an unchanged bag
        // saves the same file every time.
        let entries = {
            let mut entries: Vec<_> = distributions
                .into_iter()
                .map(|(item, ratio)| {
                    // Counted before the text moves out of the item.
                    let remaining = Some(items.iter().filter(|held| **held == item).count());
                    ItemEntry {
                        ratio,
                        text: item.raw_text,
                        remaining,
                    }
                })
                .collect();
            entries.sort_by(|a, b| a.text.cmp(&b.text));
            entries
        };

        Self {
            unique,
            items: entries,
        }
    }
}

// A table, from `tables/tables/<name>.toml`. Ranges are inclusive and must
// not overlap.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowsFile {
    #[serde(default)]
    pub unique: bool,
    pub rows: Vec<RowEntry>,
}

impl TryFrom<RowsFile> for Table<Encounter> {
    type Error = TableError;

    fn try_from(file: RowsFile) -> Result<Self, Self::Error> {
        let RowsFile { unique, rows } = file;
        let rows = rows
            .iter()
            .map(|row| {
                let encounter = Encounter::markup(row.text.strip_suffix('\n').unwrap_or(&row.text));
                let used = row.used.unwrap_or(false);
                (row.range.span(), (encounter, used))
            })
            .collect();

        Self::try_new(rows, unique)
    }
}

impl From<Table<Encounter>> for RowsFile {
    fn from(table: Table<Encounter>) -> Self {
        // `max` and `min` follow from the rows, so they aren't saved.
        let Table {
            items,
            max: _,
            min: _,
            unique,
        } = table;
        // In range order, as the table reads in a book.
        let rows = {
            let mut rows: Vec<_> = items
                .into_iter()
                .map(|(range, item)| RowEntry {
                    range: range.into(),
                    text: item.value.raw_text,
                    used: Some(!item.available),
                })
                .collect();
            rows.sort_by_key(|row| *row.range.span().start());
            rows
        };

        Self { unique, rows }
    }
}

// A ratchet, from `tables/ratchets/<name>.toml`. Everything it uses is
// defined here and owned by it, so no two ratchets share state.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RatchetFile {
    // Where it starts; left out, 0. Save files always write it.
    #[serde(default)]
    pub level: u32,
    // The lowest the level goes; left out, 0.
    #[serde(default)]
    pub floor: u32,
    #[serde(default)]
    pub hits: BTreeMap<u32, u32>,
    pub payoff: PayoffEntry,
}

impl TryFrom<RatchetFile> for Ratchet<Encounter> {
    type Error = RatchetError;

    fn try_from(file: RatchetFile) -> Result<Self, Self::Error> {
        let RatchetFile {
            level,
            floor,
            hits,
            payoff,
        } = file;
        let ratchet = Self::try_new(level, floor, Payoff::try_from(payoff)?)?;

        // A saved session brings its hits; a config file has none.
        Ok(Self {
            triggered_effects_count: hits,
            ..ratchet
        })
    }
}

impl From<Ratchet<Encounter>> for RatchetFile {
    fn from(ratchet: Ratchet<Encounter>) -> Self {
        let Ratchet {
            level,
            floor,
            payoff,
            triggered_effects_count,
        } = ratchet;

        Self {
            level,
            floor,
            hits: triggered_effects_count,
            payoff: payoff.into(),
        }
    }
}

// A player as written in `players/<name>.toml`: the ratchets they carry, by
// the name of each ratchet's own file. The one file whose saved form differs:
// a session keeps each player's full copies, see `Player`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerFile {
    #[serde(default)]
    pub ratchets: BTreeMap<String, RatchetStart>,
}

// Where a player's copy starts, if not where the ratchet's own file does:
// `level = 0` and `floor = 0` for a crewmember who kept their Trinket.
#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RatchetStart {
    pub level: Option<u32>,
    pub floor: Option<u32>,
}

// Externally tagged, so the kind is the one key under `payoff`:
// `[[payoff.thresholds]]` or `[payoff.check]`. Not flattened into the file
// for a bare `[check]`: serde can't combine `flatten` with
// `deny_unknown_fields`.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PayoffEntry {
    Thresholds(Vec<ThresholdEntry>),
    Check(CheckEntry),
}

impl TryFrom<PayoffEntry> for Payoff<Encounter> {
    type Error = RatchetError;

    fn try_from(entry: PayoffEntry) -> Result<Self, Self::Error> {
        match entry {
            PayoffEntry::Thresholds(entries) => {
                let steps = entries
                    .into_iter()
                    .map(|ThresholdEntry { at, text }| (at, Encounter::markup(&text)))
                    .collect();
                Thresholds::try_new(steps).map(Self::Thresholds)
            }
            PayoffEntry::Check(CheckEntry { die, trigger, rows }) => {
                let rows = Table::try_new(
                    rows.into_iter()
                        .map(|CheckRowEntry { range, text, uses }| {
                            let row = CheckRow {
                                effect: Encounter::markup(&text),
                                uses: uses.into(),
                            };
                            (range.span(), (row, false))
                        })
                        .collect(),
                    false,
                )
                .map_err(|source| RatchetError::Rows { source })?;
                Check::try_new(die, trigger, rows).map(Self::Check)
            }
        }
    }
}

// Thresholds and rows come out in order, so an unchanged ratchet saves the
// same file every time.
impl From<Payoff<Encounter>> for PayoffEntry {
    fn from(payoff: Payoff<Encounter>) -> Self {
        match payoff {
            // A `BTreeMap` already iterates lowest level first.
            Payoff::Thresholds(Thresholds { steps }) => Self::Thresholds(
                steps
                    .into_iter()
                    .map(|(at, effect)| ThresholdEntry {
                        at,
                        text: effect.raw_text,
                    })
                    .collect(),
            ),
            // `die` is private to the ratchet module and is only the parsed
            // form of `raw`, which is what gets written.
            Payoff::Check(Check {
                raw, trigger, rows, ..
            }) => {
                let items = {
                    let mut items: Vec<_> = rows.items.into_iter().collect();
                    items.sort_by_key(|(range, _)| *range.start());
                    items
                };
                let rows = items
                    .into_iter()
                    .map(|(range, item)| {
                        let CheckRow { effect, uses } = item.value;
                        CheckRowEntry {
                            range: range.into(),
                            text: effect.raw_text,
                            uses: uses.into(),
                        }
                    })
                    .collect();
                Self::Check(CheckEntry {
                    die: raw,
                    trigger,
                    rows,
                })
            }
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemEntry {
    pub ratio: f64,
    pub text: String,
    // Copies left, counted after the ratios are reduced by their gcd: 0.3 in
    // a 0.1-step bag is at most 3. Save files write it; left out, the entry
    // starts full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowEntry {
    pub range: RowRange,
    pub text: String,
    // Save files write it; left out, the row is still in play.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThresholdEntry {
    pub at: u32,
    pub text: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CheckEntry {
    pub die: String,
    pub trigger: Trigger,
    pub rows: Vec<CheckRowEntry>,
}

// A `RowEntry` without `used`: a check looks its rows up, it never draws
// them. What a row has used up is the ratchet's record, not the row's.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CheckRowEntry {
    pub range: RowRange,
    pub text: String,
    // How many hits apply the effect; left out, every hit does. `NonZeroU32`
    // makes serde refuse `uses = 0`, a row that could never apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uses: Option<NonZeroU32>,
}

impl From<Option<NonZeroU32>> for Uses {
    fn from(uses: Option<NonZeroU32>) -> Self {
        uses.map_or(Self::Unlimited, Self::Limited)
    }
}

impl From<Uses> for Option<NonZeroU32> {
    fn from(uses: Uses) -> Self {
        match uses {
            Uses::Unlimited => None,
            Uses::Limited(times) => Some(times),
        }
    }
}

#[cfg(test)]
mod tests {
    use figment::Figment;
    use figment::providers::{Format, Toml};
    use serde::de::DeserializeOwned;

    use super::*;
    use crate::modules::draw::Draw;

    fn parse<T: DeserializeOwned>(source: &str) -> Result<T, Box<figment::Error>> {
        Figment::from(Toml::string(source))
            .extract()
            .map_err(Box::new)
    }

    #[test]
    fn unique_defaults_to_false() {
        let file: BagFile = parse("[[items]]\nratio = 1.0\ntext = 'x'").unwrap();

        assert!(!file.unique);
        assert_eq!(file.items.len(), 1);
    }

    #[test]
    fn a_bag_file_needs_items() {
        let error = parse::<BagFile>("unique = true").err().unwrap().to_string();

        assert!(error.contains("items"), "{error}");
    }

    #[test]
    fn a_bag_cannot_hold_rows() {
        let error = parse::<BagFile>("[[rows]]\nrange = '1-2'\ntext = 'x'")
            .err()
            .unwrap()
            .to_string();

        assert!(error.contains("rows"), "{error}");
    }

    #[test]
    fn a_table_cannot_hold_items() {
        let error = parse::<RowsFile>("[[items]]\nratio = 1.0\ntext = 'x'")
            .err()
            .unwrap()
            .to_string();

        assert!(error.contains("items"), "{error}");
    }

    #[test]
    fn a_misspelled_key_is_rejected_by_name() {
        let error = parse::<BagFile>("[[items]]\nratoi = 1.0\ntext = 'x'")
            .err()
            .unwrap()
            .to_string();

        // figment points at the entry by key path rather than by line.
        assert!(error.contains("items.0.ratoi"), "{error}");
    }

    #[test]
    fn a_top_level_key_below_the_first_entry_is_rejected() {
        // The trap worth a test: after [[items]], `unique` would belong to
        // that entry, which `deny_unknown_fields` catches.
        let error = parse::<BagFile>("[[items]]\nratio = 1.0\ntext = 'x'\nunique = true")
            .err()
            .unwrap()
            .to_string();

        assert!(error.contains("unique"), "{error}");
    }

    #[test]
    fn rows_carry_a_range() {
        let file: RowsFile = parse("[[rows]]\nrange = '01-19'\ntext = 'x'").unwrap();

        assert_eq!(file.rows[0].range.span(), 1..=19);
    }

    #[test]
    fn a_bad_range_reports_its_entry() {
        let error = parse::<RowsFile>("[[rows]]\nrange = '19-1'\ntext = 'x'")
            .err()
            .unwrap()
            .to_string();

        assert!(error.contains("backwards"), "{error}");
        assert!(error.contains("rows.0.range"), "{error}");
    }

    #[test]
    fn an_entry_without_a_count_starts_full() {
        // 0.75:0.25 is 3:1 copies. `common` is drawn down to 1, `rare` states
        // nothing and keeps its 1.
        let file: BagFile = parse(
            "[[items]]\nratio = 0.75\ntext = 'common'\nremaining = 1\n\
             [[items]]\nratio = 0.25\ntext = 'rare'",
        )
        .unwrap();

        let bag = Bag::try_from(file).unwrap();

        assert_eq!(bag.remaining(), 2);
    }

    #[test]
    fn saved_entries_come_out_in_a_fixed_order() {
        let bag = Bag::try_new(
            HashMap::from([
                (Encounter::markup("c"), 0.5),
                (Encounter::markup("a"), 0.25),
                (Encounter::markup("b"), 0.25),
            ]),
            None,
            false,
        )
        .unwrap();
        let table = Table::try_new(
            HashMap::from([
                (20..=20, (Encounter::markup("z"), false)),
                (1..=9, (Encounter::markup("y"), false)),
                (10..=19, (Encounter::markup("x"), false)),
            ]),
            false,
        )
        .unwrap();

        let texts: Vec<_> = BagFile::from(bag)
            .items
            .into_iter()
            .map(|item| item.text)
            .collect();
        let ranges: Vec<_> = RowsFile::from(table)
            .rows
            .iter()
            .map(|row| row.range.to_string())
            .collect();

        assert_eq!(texts, ["a", "b", "c"]);
        assert_eq!(ranges, ["1-9", "10-19", "20"]);
    }

    #[test]
    fn a_check_row_without_uses_applies_on_every_hit() {
        let row: CheckRowEntry = parse("range = '1-5'\ntext = 'gain 5 stress'").unwrap();

        assert_eq!(Uses::from(row.uses), Uses::Unlimited);
    }

    #[test]
    fn a_check_row_with_zero_uses_is_refused() {
        let error = parse::<CheckRowEntry>("range = '1-5'\ntext = 'gain Paranoid'\nuses = 0")
            .err()
            .unwrap()
            .to_string();

        assert!(error.contains("uses"), "{error}");
    }

    #[test]
    fn check_rows_keep_their_uses_through_a_save() {
        let entry: PayoffEntry = parse(
            "[check]\n\
             die = '1d10'\n\
             trigger = 'at-or-under'\n\
             [[check.rows]]\n\
             range = '1-5'\n\
             text = 'gain 5 stress'\n\
             [[check.rows]]\n\
             range = '6-10'\n\
             text = 'gain Paranoid'\n\
             uses = 1",
        )
        .unwrap();

        let saved = PayoffEntry::from(Payoff::try_from(entry).unwrap());
        let PayoffEntry::Check(CheckEntry { rows, .. }) = saved else {
            panic!("a check came back as thresholds: {saved:?}");
        };
        let uses: Vec<_> = rows
            .iter()
            .map(|row| row.uses.map(NonZeroU32::get))
            .collect();

        assert_eq!(uses, [None, Some(1)]);
    }

    const CHECK: &str = "[payoff.check]\n\
         die = '1d10'\n\
         trigger = 'at-or-under'\n\
         [[payoff.check.rows]]\n\
         range = '1-10'\n\
         text = 'gain 5 stress'";

    #[test]
    fn a_ratchet_without_a_floor_bottoms_out_at_zero() {
        let ratchet: Ratchet<Encounter> = parse(CHECK).unwrap();

        assert_eq!(ratchet.floor, 0);
    }

    #[test]
    fn a_ratchet_starting_below_its_floor_is_refused() {
        let error = parse::<Ratchet<Encounter>>(&format!("level = 3\nfloor = 5\n{CHECK}"))
            .unwrap_err()
            .to_string();

        assert!(error.contains("below the floor of 5"), "{error}");
    }

    #[test]
    fn a_ratchet_keeps_its_floor_through_a_save() {
        let ratchet: Ratchet<Encounter> = parse(&format!("level = 7\nfloor = 5\n{CHECK}")).unwrap();

        let saved = RatchetFile::from(ratchet);

        assert_eq!((saved.level, saved.floor), (7, 5));
    }
}
