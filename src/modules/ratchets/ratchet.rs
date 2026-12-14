use std::collections::BTreeMap;
use std::fmt::{self, Debug, Display};
use std::num::NonZeroU32;
use std::ops::RangeInclusive;

use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::modules::config::RatchetFile;
use crate::modules::markup::DiceExpr;
use crate::modules::tables::{Table, TableError};
use crate::modules::track::{Moved, Track};

// A score that moves, and what it leads to. The state is the level and the
// record of check hits; the floor and the payoff are the definition from the
// file, so two ratchets made from one file differ only in that state.
//
// Fields are `pub(crate)` for the file conversions in `config/file.rs`, as
// `Bag`'s and `Table`'s are.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(
    try_from = "RatchetFile",
    into = "RatchetFile",
    bound(
        deserialize = "Ratchet<T>: TryFrom<RatchetFile>, \
        <Ratchet<T> as TryFrom<RatchetFile>>::Error: Display",
        serialize = "Ratchet<T>: Clone + Into<RatchetFile>"
    )
)]
pub struct Ratchet<T> {
    pub(crate) level: u32,
    // The lowest the level goes, by `pull` or by clearing: the Bends never
    // drops below 5.
    pub(crate) floor: u32,
    pub(crate) payoff: Payoff<T>,
    // How many times each check row has been hit, keyed by the start of the
    // row's range. Hits on a used-up row are counted too.
    pub(crate) triggered_effects_count: BTreeMap<u32, u32>,
}

impl<T> Ratchet<T> {
    // Each payoff validates itself in its own `try_new`, so only the level
    // and the floor are checked here.
    pub(crate) fn try_new(level: u32, floor: u32, payoff: Payoff<T>) -> Result<Self, RatchetError> {
        if level < floor {
            return Err(RatchetError::BelowFloor { level, floor });
        }

        Ok(Self {
            level,
            floor,
            payoff,
            triggered_effects_count: BTreeMap::default(),
        })
    }

    // Rolls the check against the level and records a hit. The check itself
    // keeps no state, so whether a hit row still has uses left is decided
    // here, from the count before this hit.
    pub(crate) fn check(&mut self, rng: &mut impl Rng) -> Result<Outcome<'_, T>, RatchetError> {
        // Taken apart so the roll can borrow the payoff while the count is
        // updated: the borrow checker allows that for separate fields.
        let Self {
            level,
            floor: _,
            payoff,
            triggered_effects_count,
        } = self;
        let Payoff::Check(check) = payoff else {
            return Ok(Outcome::NoCheck);
        };

        match check.roll(*level, rng)? {
            Roll::Safe { roll } => Ok(Outcome::Safe { roll }),
            Roll::Hit {
                roll,
                range,
                effect,
                uses,
            } => {
                let count = triggered_effects_count.entry(*range.start()).or_insert(0);
                let applies = match uses {
                    Uses::Unlimited => true,
                    Uses::Limited(times) => *count < times.get(),
                };
                *count += 1;

                if applies {
                    Ok(Outcome::Applied { roll, effect })
                } else {
                    Ok(Outcome::Exhausted { roll, effect })
                }
            }
        }
    }

    // What the ratchet has done so far: for a check, each row it has hit, in
    // roll order; for thresholds, the steps in force at its level.
    pub(crate) fn effects(&self) -> Effects<'_, T> {
        let Self {
            level,
            floor: _,
            payoff,
            triggered_effects_count,
        } = self;

        match payoff {
            Payoff::Thresholds(thresholds) => Effects::Steps(thresholds.active(*level)),
            Payoff::Check(check) => Effects::Hits(
                triggered_effects_count
                    .iter()
                    // Hits are keyed by the start of their row's range. A
                    // hand-edited save can name a number no row covers,
                    // which has nothing to show.
                    .filter_map(|(start, hits)| {
                        let (_, CheckRow { effect, uses }) = check.rows.at(*start)?;
                        let hits = *hits;
                        let applied = uses.applied(hits);
                        Some(RowHits {
                            effect,
                            hits,
                            applied,
                        })
                    })
                    .collect(),
            ),
        }
    }
}

// What a ratchet has done, as `Ratchet::effects` gives it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Effects<'ratchet, T> {
    // Each check row hit so far, in roll order.
    Hits(Vec<RowHits<'ratchet, T>>),
    // The threshold steps in force at the level, lowest first.
    Steps(Vec<&'ratchet T>),
}

// A check row that has come up, and how many of those times it applied.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RowHits<'ratchet, T> {
    pub(crate) effect: &'ratchet T,
    pub(crate) hits: u32,
    pub(crate) applied: u32,
}

// What a ratchet's check came to, once the hit is weighed against the record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Outcome<'rows, T> {
    // The payoff is thresholds: its effects follow the level, nothing rolls.
    NoCheck,
    // The roll missed the trigger.
    Safe { roll: u32 },
    // The roll hit a row with uses left, so its effect applies.
    Applied { roll: u32, effect: &'rows T },
    // The roll hit a row that has used up its uses, so nothing applies.
    Exhausted { roll: u32, effect: &'rows T },
}

impl<T> Track for Ratchet<T> {
    fn level(&self) -> u32 {
        self.level
    }

    // Saturates rather than overflowing: the amount comes from the user.
    fn push(&mut self, amount: u32) -> Moved {
        let from = self.level;
        let to = from.saturating_add(amount);
        self.level = to;
        Moved { from, to }
    }

    fn pull(&mut self, amount: u32) -> Moved {
        let from = self.level;
        let to = from.saturating_sub(amount).max(self.floor);
        self.level = to;
        Moved { from, to }
    }

    fn clear(&mut self) {
        self.level = self.floor;
        self.triggered_effects_count = BTreeMap::default();
    }
}

// What the score leads to. Mirrored in the file by `PayoffEntry`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Payoff<T> {
    Thresholds(Thresholds<T>),
    Check(Check<T>),
}

// Effects that switch on as the level reaches fixed points, and off again
// when it drops below them. No roll: every one at or under the level is in
// force.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Thresholds<T> {
    // Keyed by the level each effect switches on at, so they stay in order
    // and a level can't hold two.
    pub(crate) steps: BTreeMap<u32, T>,
}

impl<T> Thresholds<T> {
    pub(crate) fn try_new(steps: Vec<(u32, T)>) -> Result<Self, RatchetError> {
        if steps.is_empty() {
            return Err(RatchetError::Rows {
                source: TableError::Empty,
            });
        }

        let mut map: BTreeMap<u32, T> = BTreeMap::new();
        for (at, effect) in steps {
            if map.insert(at, effect).is_some() {
                return Err(RatchetError::Repeated(at));
            }
        }

        Ok(Self { steps: map })
    }

    // In force at the given `level`, lowest first.
    pub(crate) fn active(&self, level: u32) -> Vec<&T> {
        self.steps.range(..=level).map(|(_, item)| item).collect()
    }
}

// A die rolled against the level. A hit picks the row the roll lands on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Check<T> {
    die: DiceExpr,
    // The spelling from the file, written back on save: `DiceExpr` keeps
    // only the parsed terms.
    pub(crate) raw: String,
    pub(crate) trigger: Trigger,
    // A `Table` for its range validation and `at` lookup; never drawn from.
    // Covers every roll the die can make, so a hit always lands on a row.
    pub(crate) rows: Table<CheckRow<T>>,
}

// A check's row as the file defines it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct CheckRow<T> {
    pub(crate) effect: T,
    pub(crate) uses: Uses,
}

// How many hits on a row apply its effect. In the file, a row without `uses`
// is `Unlimited`.
#[derive(Copy, Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Uses {
    // Every hit applies, as with "gain 5 stress".
    Unlimited,
    // Only the first hits apply, as with "gain Paranoid" at 1.
    Limited(NonZeroU32),
}

impl Uses {
    // How many of the given number of `hits` applied: all of them, or as many
    // as the limit allows.
    fn applied(self, hits: u32) -> u32 {
        match self {
            Self::Unlimited => hits,
            Self::Limited(times) => hits.min(times.get()),
        }
    }
}

impl<T> Check<T> {
    // Fails rather than panics: the die and rows come from a file edited by
    // hand.
    pub(crate) fn try_new(
        raw: String,
        trigger: Trigger,
        rows: Table<CheckRow<T>>,
    ) -> Result<Self, RatchetError> {
        let Some(die) = DiceExpr::parse(&raw) else {
            return Err(RatchetError::Die(raw));
        };

        let (start, end) = die.span().into_inner();
        let (Ok(start), Ok(end)) = (u32::try_from(start), u32::try_from(end)) else {
            return Err(RatchetError::Negative(start));
        };

        let uncovered: Vec<_> = (start..=end)
            .filter(|roll| rows.at(*roll).is_none())
            .collect();
        if uncovered.is_empty() {
            Ok(Self {
                die,
                raw,
                trigger,
                rows,
            })
        } else {
            Err(RatchetError::Uncovered(uncovered))
        }
    }

    pub(crate) fn roll(&self, level: u32, rng: &mut impl Rng) -> Result<Roll<'_, T>, RatchetError> {
        let total = self.die.eval(rng);
        let roll = u32::try_from(total).map_err(|_| RatchetError::Negative(total))?;

        if self.trigger.check(roll, level) {
            let (range, CheckRow { effect, uses }) = self
                .rows
                .at(roll)
                .ok_or_else(|| RatchetError::Uncovered(vec![roll]))?;

            Ok(Roll::Hit {
                roll,
                range,
                effect,
                uses: *uses,
            })
        } else {
            Ok(Roll::Safe { roll })
        }
    }
}

// Which side of the level a roll has to land on to hit. Set per file,
// because tracks differ: Panic-style checks hit at or under the score.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trigger {
    AtOrUnder,
    AtOrOver,
}

impl Trigger {
    fn check(&self, roll: u32, level: u32) -> bool {
        match self {
            Self::AtOrOver => roll >= level,
            Self::AtOrUnder => roll <= level,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Roll<'rows, T> {
    Safe {
        roll: u32,
    },
    // Carries the row's range and uses, for the ratchet to look up and
    // weigh against its record of hits.
    Hit {
        roll: u32,
        range: &'rows RangeInclusive<u32>,
        effect: &'rows T,
        uses: Uses,
    },
}

// Why a ratchet could not be built. The loader adds the file name.
#[derive(Debug, Eq, PartialEq)]
pub enum RatchetError {
    // Two thresholds at one level.
    Repeated(u32),
    // `die` is not a dice expression.
    Die(String),
    Rows { source: TableError },
    // The die's lowest roll, which is below 0 where no row can be.
    Negative(i64),
    // A roll the die can make lands on no row.
    Uncovered(Vec<u32>),
    // The level starts below the lowest it is allowed to go.
    BelowFloor { level: u32, floor: u32 },
}

impl Display for RatchetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Repeated(at) => {
                write!(f, "Repeated at {at}")
            }
            Self::Die(str) => {
                write!(f, "Invalid Die expression {str}")
            }
            Self::Rows { source } => {
                write!(f, "{source}")
            }
            Self::Negative(at) => {
                write!(f, "Negative {at}")
            }
            Self::Uncovered(rolls) => {
                let listed = rolls
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(f, "Uncovered at {listed}")
            }
            Self::BelowFloor { level, floor } => write!(
                f,
                "level {level} is below the floor of {floor}, raise `level` or lower `floor`"
            ),
        }
    }
}

impl std::error::Error for RatchetError {}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use proptest::arbitrary::any;
    use proptest::strategy::{Just, Strategy};
    use proptest::{prop_assert, prop_oneof, proptest};
    use rand::SeedableRng;

    use super::*;
    use crate::modules::generator::Generator;

    // -- helpers ------------------------------------------------------------

    // For checks whose die can only roll one number, where any seed will do.
    fn rng() -> Generator {
        Generator::seed_from_u64(0)
    }

    // A check's rows that apply on every hit, none of them used.
    fn rows(entries: Vec<(RangeInclusive<u32>, &str)>) -> Table<CheckRow<String>> {
        rows_with_uses(
            entries
                .into_iter()
                .map(|(range, text)| (range, text, Uses::Unlimited))
                .collect(),
        )
    }

    fn rows_with_uses(entries: Vec<(RangeInclusive<u32>, &str, Uses)>) -> Table<CheckRow<String>> {
        Table::try_new(
            entries
                .into_iter()
                .map(|(range, text, uses)| {
                    let row = CheckRow {
                        effect: text.to_string(),
                        uses,
                    };
                    (range, (row, false))
                })
                .collect(),
            false,
        )
        .unwrap()
    }

    // A table with one row, 1-10, that the table itself has marked used.
    fn used_row(text: &str) -> Table<CheckRow<String>> {
        let row = CheckRow {
            effect: text.to_string(),
            uses: Uses::Unlimited,
        };
        Table::try_new(HashMap::from([(1..=10, (row, true))]), false).unwrap()
    }

    fn times(uses: u32) -> Uses {
        Uses::Limited(NonZeroU32::new(uses).unwrap())
    }

    // A ratchet whose check always rolls 3 and hits when that is at or over
    // the given `level`, so at 0 every roll hits.
    fn ratchet(level: u32, rows: Table<CheckRow<String>>) -> Ratchet<String> {
        let check = Check::try_new("3".to_string(), Trigger::AtOrOver, rows).unwrap();
        Ratchet::try_new(level, 0, Payoff::Check(check)).unwrap()
    }

    fn check(
        raw: &str,
        trigger: Trigger,
        entries: Vec<(RangeInclusive<u32>, &str)>,
    ) -> Check<String> {
        Check::try_new(raw.to_string(), trigger, rows(entries)).unwrap()
    }

    // Whether the given `roll` should hit, written out here rather than
    // calling `Trigger`, so a mistake there can't pass by agreeing with
    // itself.
    fn hits(trigger: Trigger, roll: u32, level: u32) -> bool {
        match trigger {
            Trigger::AtOrUnder => roll <= level,
            Trigger::AtOrOver => roll >= level,
        }
    }

    fn triggers() -> impl Strategy<Value = Trigger> {
        prop_oneof![Just(Trigger::AtOrUnder), Just(Trigger::AtOrOver)]
    }

    // -- try_new --------------------------------------------------------------

    #[test]
    fn rows_that_cover_every_roll_make_a_check() {
        let result = Check::try_new(
            "1d10".to_string(),
            Trigger::AtOrUnder,
            rows(vec![(1..=5, "a nosebleed"), (6..=10, "gain Paranoid")]),
        );

        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn a_die_that_is_not_a_dice_expression_is_refused_with_its_spelling() {
        let error = Check::try_new(
            "1d".to_string(),
            Trigger::AtOrUnder,
            rows(vec![(1..=10, "gain Paranoid")]),
        )
        .unwrap_err();

        assert_eq!(error, RatchetError::Die("1d".to_string()));
    }

    #[test]
    fn a_die_that_can_roll_below_zero_is_refused_with_its_lowest_roll() {
        // 1d6-1d4 spans -3..=5.
        let error = Check::try_new(
            "1d6-1d4".to_string(),
            Trigger::AtOrUnder,
            rows(vec![(0..=5, "gain 5 stress")]),
        )
        .unwrap_err();

        assert_eq!(error, RatchetError::Negative(-3));
    }

    #[test]
    fn a_die_that_can_roll_zero_is_allowed() {
        let result = Check::try_new(
            "1d10-1".to_string(),
            Trigger::AtOrUnder,
            rows(vec![(0..=9, "gain 5 stress")]),
        );

        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn every_roll_that_lands_on_no_row_is_listed_in_order() {
        let error = Check::try_new(
            "1d10".to_string(),
            Trigger::AtOrUnder,
            rows(vec![(1..=3, "a nosebleed"), (7..=10, "gain Paranoid")]),
        )
        .unwrap_err();

        assert_eq!(error, RatchetError::Uncovered(vec![4, 5, 6]));
    }

    // The ends of an inclusive range are where off-by-one mistakes live.
    #[test]
    fn the_lowest_and_highest_rolls_need_rows_too() {
        let error = Check::try_new(
            "1d10".to_string(),
            Trigger::AtOrUnder,
            rows(vec![(2..=9, "gain 5 stress")]),
        )
        .unwrap_err();

        assert_eq!(error, RatchetError::Uncovered(vec![1, 10]));
    }

    #[test]
    fn rows_the_die_cannot_reach_are_allowed() {
        let result = Check::try_new(
            "1d6".to_string(),
            Trigger::AtOrUnder,
            rows(vec![(1..=6, "a nosebleed"), (7..=10, "gain Paranoid")]),
        );

        assert!(result.is_ok(), "{result:?}");
    }

    // The table's `used` flag is not the check's business: the ratchet keeps
    // the record of hits.
    #[test]
    fn a_used_row_still_covers_its_rolls() {
        let result = Check::try_new(
            "1d10".to_string(),
            Trigger::AtOrUnder,
            used_row("gain Paranoid"),
        );

        assert!(result.is_ok(), "{result:?}");
    }

    // -- roll -----------------------------------------------------------------

    #[test]
    fn at_or_under_hits_on_a_roll_equal_to_the_level() {
        let check = check("4", Trigger::AtOrUnder, vec![(1..=10, "gain 5 stress")]);

        assert_eq!(
            check.roll(4, &mut rng()).unwrap(),
            Roll::Hit {
                roll: 4,
                range: &(1..=10),
                effect: &"gain 5 stress".to_string(),
                uses: Uses::Unlimited,
            }
        );
    }

    #[test]
    fn at_or_under_is_safe_on_a_roll_over_the_level() {
        let check = check("5", Trigger::AtOrUnder, vec![(1..=10, "gain 5 stress")]);

        assert_eq!(check.roll(4, &mut rng()).unwrap(), Roll::Safe { roll: 5 });
    }

    #[test]
    fn at_or_over_hits_on_a_roll_equal_to_the_level() {
        let check = check("4", Trigger::AtOrOver, vec![(1..=10, "gain 5 stress")]);

        assert_eq!(
            check.roll(4, &mut rng()).unwrap(),
            Roll::Hit {
                roll: 4,
                range: &(1..=10),
                effect: &"gain 5 stress".to_string(),
                uses: Uses::Unlimited,
            }
        );
    }

    #[test]
    fn at_or_over_is_safe_on_a_roll_under_the_level() {
        let check = check("3", Trigger::AtOrOver, vec![(1..=10, "gain 5 stress")]);

        assert_eq!(check.roll(4, &mut rng()).unwrap(), Roll::Safe { roll: 3 });
    }

    #[test]
    fn a_hit_names_the_row_the_roll_lands_on() {
        let check = check(
            "7",
            Trigger::AtOrUnder,
            vec![(1..=5, "a nosebleed"), (6..=10, "gain Paranoid")],
        );

        assert_eq!(
            check.roll(10, &mut rng()).unwrap(),
            Roll::Hit {
                roll: 7,
                range: &(6..=10),
                effect: &"gain Paranoid".to_string(),
                uses: Uses::Unlimited,
            }
        );
    }

    // A check keeps no record of what it hit: the ratchet does that, and
    // decides whether a once-only row applies again.
    #[test]
    fn a_check_hits_the_same_row_every_time_it_is_rolled() {
        let check = check("3", Trigger::AtOrUnder, vec![(1..=10, "gain Paranoid")]);

        let first = check.roll(5, &mut rng()).unwrap();
        let second = check.roll(5, &mut rng()).unwrap();

        assert_eq!(first, second);
    }

    #[test]
    fn a_used_row_is_still_hit() {
        let check = Check::try_new(
            "3".to_string(),
            Trigger::AtOrUnder,
            used_row("gain Paranoid"),
        )
        .unwrap();

        let outcome = check.roll(5, &mut rng()).unwrap();

        assert!(matches!(outcome, Roll::Hit { roll: 3, .. }), "{outcome:?}");
    }

    // -- ratchet check --------------------------------------------------------

    #[test]
    fn a_row_with_uses_left_applies_its_effect() {
        let mut ratchet = ratchet(0, rows_with_uses(vec![(1..=10, "gain Paranoid", times(1))]));

        assert_eq!(
            ratchet.check(&mut rng()).unwrap(),
            Outcome::Applied {
                roll: 3,
                effect: &"gain Paranoid".to_string(),
            }
        );
    }

    #[test]
    fn a_row_that_has_used_up_its_uses_applies_nothing() {
        let mut ratchet = ratchet(0, rows_with_uses(vec![(1..=10, "gain Paranoid", times(1))]));

        // Each outcome borrows the ratchet, so it is looked at before the
        // next check.
        assert!(matches!(
            ratchet.check(&mut rng()).unwrap(),
            Outcome::Applied { .. }
        ));
        assert_eq!(
            ratchet.check(&mut rng()).unwrap(),
            Outcome::Exhausted {
                roll: 3,
                effect: &"gain Paranoid".to_string(),
            }
        );
    }

    #[test]
    fn a_row_applies_as_many_times_as_its_uses_allow() {
        let mut ratchet = ratchet(0, rows_with_uses(vec![(1..=10, "gain 5 stress", times(2))]));

        let applied: Vec<_> = (0..3)
            .map(|_| matches!(ratchet.check(&mut rng()).unwrap(), Outcome::Applied { .. }))
            .collect();

        assert_eq!(applied, vec![true, true, false]);
    }

    #[test]
    fn an_unlimited_row_applies_on_every_hit() {
        let mut ratchet = ratchet(0, rows(vec![(1..=10, "gain 5 stress")]));

        for _ in 0..5 {
            let outcome = ratchet.check(&mut rng()).unwrap();

            assert!(matches!(outcome, Outcome::Applied { .. }), "{outcome:?}");
        }
    }

    #[test]
    fn every_hit_is_counted_even_once_a_row_is_used_up() {
        let mut ratchet = ratchet(0, rows_with_uses(vec![(1..=10, "gain Paranoid", times(1))]));

        for _ in 0..3 {
            ratchet.check(&mut rng()).unwrap();
        }

        assert_eq!(ratchet.triggered_effects_count, BTreeMap::from([(1, 3)]));
    }

    #[test]
    fn a_safe_roll_records_nothing() {
        let mut ratchet = ratchet(5, rows(vec![(1..=10, "gain 5 stress")]));

        assert_eq!(
            ratchet.check(&mut rng()).unwrap(),
            Outcome::Safe { roll: 3 }
        );
        assert!(ratchet.triggered_effects_count.is_empty());
    }

    #[test]
    fn clearing_a_ratchet_lets_a_used_up_row_apply_again() {
        let mut ratchet = ratchet(0, rows_with_uses(vec![(1..=10, "gain Paranoid", times(1))]));
        ratchet.check(&mut rng()).unwrap();

        ratchet.clear();
        let outcome = ratchet.check(&mut rng()).unwrap();

        assert!(matches!(outcome, Outcome::Applied { .. }), "{outcome:?}");
    }

    #[test]
    fn pushing_raises_the_level_and_says_from_where() {
        let mut ratchet = ratchet(5, rows(vec![(1..=10, "gain 5 stress")]));

        assert_eq!(ratchet.push(7), Moved { from: 5, to: 12 });
        assert_eq!(ratchet.level(), 12);
    }

    #[test]
    fn pulling_lowers_the_level_and_stops_at_zero() {
        let mut ratchet = ratchet(5, rows(vec![(1..=10, "gain 5 stress")]));

        assert_eq!(ratchet.pull(3), Moved { from: 5, to: 2 });
        assert_eq!(ratchet.pull(3), Moved { from: 2, to: 0 });
        assert_eq!(ratchet.level(), 0);
    }

    #[test]
    fn pulling_stops_at_the_floor() {
        let check = check("3", Trigger::AtOrOver, vec![(1..=10, "gain 5 stress")]);
        let mut ratchet = Ratchet::try_new(7, 5, Payoff::Check(check)).unwrap();

        assert_eq!(ratchet.pull(4), Moved { from: 7, to: 5 });
        assert_eq!(ratchet.pull(1), Moved { from: 5, to: 5 });
    }

    #[test]
    fn clearing_goes_back_to_the_floor() {
        let check = check("3", Trigger::AtOrOver, vec![(1..=10, "gain 5 stress")]);
        let mut ratchet = Ratchet::try_new(12, 5, Payoff::Check(check)).unwrap();

        ratchet.clear();

        assert_eq!(ratchet.level(), 5);
    }

    #[test]
    fn a_level_below_its_floor_is_refused() {
        let check = check("3", Trigger::AtOrOver, vec![(1..=10, "gain 5 stress")]);

        let error = Ratchet::try_new(3, 5, Payoff::Check(check)).unwrap_err();

        assert_eq!(error, RatchetError::BelowFloor { level: 3, floor: 5 });
    }

    #[test]
    fn moving_the_level_keeps_the_hits() {
        let mut ratchet = ratchet(0, rows(vec![(1..=10, "gain 5 stress")]));
        ratchet.check(&mut rng()).unwrap();

        ratchet.push(4);
        ratchet.pull(2);

        assert_eq!(ratchet.triggered_effects_count, BTreeMap::from([(1, 1)]));
    }

    #[test]
    fn effects_list_each_row_hit_with_how_often_it_applied() {
        let mut ratchet = ratchet(
            0,
            rows_with_uses(vec![
                (1..=5, "gain 5 stress", Uses::Unlimited),
                (6..=10, "gain Paranoid", times(1)),
            ]),
        );
        ratchet.triggered_effects_count = BTreeMap::from([(1, 3), (6, 2)]);

        let Effects::Hits(rows) = ratchet.effects() else {
            panic!("a check listed threshold steps");
        };
        let listed: Vec<_> = rows
            .iter()
            .map(|row| (row.effect.as_str(), row.hits, row.applied))
            .collect();

        assert_eq!(listed, [("gain 5 stress", 3, 3), ("gain Paranoid", 2, 1)]);
    }

    #[test]
    fn a_check_nothing_has_hit_lists_nothing() {
        let ratchet = ratchet(0, rows(vec![(1..=10, "gain 5 stress")]));

        assert_eq!(ratchet.effects(), Effects::Hits(Vec::new()));
    }

    #[test]
    fn effects_of_thresholds_are_the_steps_in_force() {
        let thresholds =
            Thresholds::try_new(vec![(3, "shaking".to_string()), (6, "lost".to_string())]).unwrap();
        let ratchet = Ratchet::try_new(5, 0, Payoff::Thresholds(thresholds)).unwrap();
        let shaking = "shaking".to_string();

        assert_eq!(ratchet.effects(), Effects::Steps(vec![&shaking]));
    }

    #[test]
    fn a_ratchet_with_thresholds_has_no_check() {
        let thresholds = Thresholds::try_new(vec![(3, "gain 5 stress".to_string())]).unwrap();
        let mut ratchet = Ratchet::try_new(5, 0, Payoff::Thresholds(thresholds)).unwrap();

        assert_eq!(ratchet.check(&mut rng()).unwrap(), Outcome::NoCheck);
    }

    proptest! {
        #[test]
        fn a_roll_hits_exactly_when_its_trigger_says_so(level in 0..=21_u32, trigger in triggers(), seed in any::<u64>()) {
            let check = check(
                "1d20",
                trigger,
                vec![(1..=10, "a nosebleed"), (11..=20, "gain Paranoid")],
            );

            let mut rng = Generator::seed_from_u64(seed);
            for _ in 0..20 {
                match check.roll(level, &mut rng).unwrap() {
                    Roll::Safe { roll } => {
                        prop_assert!(!hits(trigger, roll, level), "{trigger:?} at {level} was safe on {roll}");
                    }
                    Roll::Hit { roll, range, effect: _, uses: _ } => {
                        prop_assert!(hits(trigger, roll, level), "{trigger:?} at {level} hit on {roll}");
                        prop_assert!(range.contains(&roll), "{roll} hit the row {range:?}");
                    }
                }
            }
        }

        #[test]
        fn a_roll_stays_within_what_the_die_can_roll(
            n in 1..=5_u32,
            sides in 1..=20_u32,
            level in 0..=100_u32,
            trigger in triggers(),
            seed in any::<u64>(),
        ) {
            let raw = format!("{n}d{sides}");
            let check = check(&raw, trigger, vec![(0..=100, "gain 5 stress")]);

            let mut rng = Generator::seed_from_u64(seed);
            for _ in 0..20 {
                let (Roll::Safe { roll } | Roll::Hit { roll, .. }) = check.roll(level, &mut rng).unwrap();

                prop_assert!((n..=n * sides).contains(&roll), "{raw} rolled {roll}");
            }
        }
    }
}
