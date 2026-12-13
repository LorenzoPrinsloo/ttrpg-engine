use std::collections::BTreeMap;
use std::fmt::{self, Display};

use serde::{Deserialize, Serialize};

use crate::modules::config::{PlayerFile, RatchetStart};
use crate::modules::encounters::Encounter;
use crate::modules::ratchets::{Ratchet, RatchetError};

// One person at the table and what they carry: for now, their own copies of
// ratchets, each with its own level and hits.
//
// Saved as it stands rather than through `PlayerFile`. The file only names
// the ratchets and where they start, and a save has to keep the whole copy.
#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct Player {
    pub(crate) ratchets: BTreeMap<String, Ratchet<Encounter>>,
}

impl Player {
    // Copies each ratchet the given `file` names out of `definitions`, started
    // where the file says. Each copy is built like any ratchet, so one starting
    // below its floor is refused here too.
    pub(crate) fn try_new(
        file: PlayerFile,
        definitions: &BTreeMap<String, Ratchet<Encounter>>,
    ) -> Result<Self, PlayerError> {
        let PlayerFile { ratchets } = file;
        let ratchets = ratchets
            .into_iter()
            .map(|(name, RatchetStart { level, floor })| {
                let Some(definition) = definitions.get(&name) else {
                    return Err(PlayerError::UnknownRatchet { name });
                };
                let level = level.unwrap_or(definition.level);
                let floor = floor.unwrap_or(definition.floor);

                // Cloned on purpose: each copy owns its payoff, as every
                // ratchet does.
                match Ratchet::try_new(level, floor, definition.payoff.clone()) {
                    Ok(ratchet) => Ok((name, ratchet)),
                    Err(source) => Err(PlayerError::Ratchet { name, source }),
                }
            })
            .collect::<Result<_, _>>()?;

        Ok(Self { ratchets })
    }
}

// Why a player could not be built. The loader adds the file's path.
#[derive(Debug, Eq, PartialEq)]
pub enum PlayerError {
    // The file names a ratchet that has no file of its own.
    UnknownRatchet { name: String },
    Ratchet { name: String, source: RatchetError },
}

impl Display for PlayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownRatchet { name } => write!(
                f,
                "there is no ratchets/{name}.toml for the ratchet {name:?}, add one or fix the name"
            ),
            Self::Ratchet { name, source } => write!(f, "{name}: {source}"),
        }
    }
}

impl std::error::Error for PlayerError {}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::modules::ratchets::{Check, CheckRow, Payoff, Trigger, Uses};
    use crate::modules::tables::Table;

    // The ratchets a player file can name: "bends", starting at level 5 with
    // a floor of 5.
    fn definitions() -> BTreeMap<String, Ratchet<Encounter>> {
        let row = CheckRow {
            effect: Encounter::markup("gain Paranoid"),
            uses: Uses::Unlimited,
        };
        let rows = Table::try_new(HashMap::from([(1..=10, (row, false))]), false).unwrap();
        let check = Check::try_new("1d10".to_string(), Trigger::AtOrUnder, rows).unwrap();
        let bends = Ratchet::try_new(5, 5, Payoff::Check(check)).unwrap();

        BTreeMap::from([("bends".to_string(), bends)])
    }

    fn file(name: &str, level: Option<u32>, floor: Option<u32>) -> PlayerFile {
        PlayerFile {
            ratchets: BTreeMap::from([(name.to_string(), RatchetStart { level, floor })]),
        }
    }

    #[test]
    fn a_copy_starts_where_the_ratchets_own_file_does() {
        let player = Player::try_new(file("bends", None, None), &definitions()).unwrap();

        let bends = &player.ratchets["bends"];
        assert_eq!((bends.level, bends.floor), (5, 5));
    }

    #[test]
    fn a_player_can_start_a_copy_elsewhere() {
        // A crewmember who kept their Trinket.
        let player = Player::try_new(file("bends", Some(0), Some(0)), &definitions()).unwrap();

        let bends = &player.ratchets["bends"];
        assert_eq!((bends.level, bends.floor), (0, 0));
    }

    #[test]
    fn a_ratchet_with_no_file_is_refused() {
        let error = Player::try_new(file("bendz", None, None), &definitions()).unwrap_err();

        assert_eq!(
            error,
            PlayerError::UnknownRatchet {
                name: "bendz".to_string()
            }
        );
    }

    #[test]
    fn a_copy_starting_below_its_floor_is_refused() {
        let error = Player::try_new(file("bends", Some(3), None), &definitions()).unwrap_err();

        assert!(
            matches!(&error, PlayerError::Ratchet { name, .. } if name == "bends"),
            "{error}"
        );
    }
}
