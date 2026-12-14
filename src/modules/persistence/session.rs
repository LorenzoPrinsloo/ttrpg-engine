use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::bags::Bag;
use crate::encounters::Encounter;
use crate::modules::config::{Tables, fingerprint, hash_key};
use crate::modules::generator::Generator;
use crate::modules::persistence::log::Position;
use crate::modules::players::Player;
use crate::modules::ratchets::Ratchet;
use crate::modules::tables::Table;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(crate) struct SessionFile {
    pub(crate) version: u32,
    // The generator as the last command left it, so a restart carries on
    // with the next numbers rather than fresh ones. A format 2 file, from
    // before a session kept one, starts a fresh one.
    #[serde(default = "rand::make_rng")]
    pub(crate) generator: Generator,
    // Where in its log the session is. `None` in the start of a segment,
    // and in a file from before sessions kept a log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) log: Option<Position>,
    pub(crate) config_hashes: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) bags: BTreeMap<String, Bag<Encounter>>,
    #[serde(default)]
    pub(crate) tables: BTreeMap<String, Table<Encounter>>,
    #[serde(default)]
    pub(crate) ratchets: BTreeMap<String, Ratchet<Encounter>>,
    #[serde(default)]
    pub(crate) players: BTreeMap<String, Player>,
}

impl SessionFile {
    // The newest format this build reads. A file saying more came from a
    // newer build, and may hold fields this one would drop on the next save.
    // 2 added ratchets and players: a build reading only 1 would drop them on
    // its save. 3 added the generator, which a build reading only 2 would
    // drop, and the session would carry on as if freshly seeded.
    pub(crate) const VERSION: u32 = 3;

    // What gets written to disk: everything in the given `current` as it
    // stands, with the fingerprints of the files it was loaded from, and the
    // given `generator`. Its place in the log is the caller's to add, with
    // `at`.
    pub(crate) fn capture(current: &Tables, generator: &Generator) -> Self {
        let Tables {
            bags,
            tables,
            ratchets,
            players,
            hashes,
        } = current;

        Self {
            version: Self::VERSION,
            generator: generator.clone(),
            log: None,
            config_hashes: hashes.clone(),
            bags: bags.clone(),
            tables: tables.clone(),
            ratchets: ratchets.clone(),
            players: players.clone(),
        }
    }

    // The session as saved just after the given `position` in its log.
    pub(crate) fn at(self, position: Position) -> Self {
        Self {
            log: Some(position),
            ..self
        }
    }

    // The fingerprint the log keeps of the session. Its place in the log is
    // left out: replay can't know it in advance, and doesn't need to.
    pub(crate) fn state(&self) -> String {
        // Taken apart in full, so a field added to the file has to be thought
        // about here too.
        let Self {
            version,
            generator,
            log: _,
            config_hashes,
            bags,
            tables,
            ratchets,
            players,
        } = self;
        let game = (bags, tables, ratchets, players);
        let unplaced = (version, generator, config_hashes, game);
        let json = serde_json::to_vec(&unplaced)
            .expect("internal error: a session file has only string keys to serialise");
        fingerprint(&json)
    }

    // Lays the saved state over a freshly loaded config. A bag or table only
    // comes back if its file is byte for byte what it was at the save: an
    // edited file may have new entries or ratios the saved one knows nothing
    // of, so it starts full instead. Returns a note for each one that did not
    // come back, for the user to read.
    pub(crate) fn restore(self, fresh: &mut Tables) -> Vec<String> {
        // Taken apart in full, so a field added to the file has to be thought
        // about here too.
        // The generator is the caller's to take out first.
        let Self {
            version: _,
            generator: _,
            log: _,
            config_hashes,
            bags,
            tables,
            ratchets,
            players,
        } = self;

        let bag_notes =
            restore_section("bags", bags, &mut fresh.bags, &config_hashes, &fresh.hashes);
        let table_notes = restore_section(
            "tables",
            tables,
            &mut fresh.tables,
            &config_hashes,
            &fresh.hashes,
        );

        let ratchet_notes = restore_section(
            "ratchets",
            ratchets,
            &mut fresh.ratchets,
            &config_hashes,
            &fresh.hashes,
        );

        let player_notes =
            restore_players(players, &mut fresh.players, &config_hashes, &fresh.hashes);

        [bag_notes, table_notes, ratchet_notes, player_notes].concat()
    }
}

fn restore_section<S>(
    section: &str,
    saved: BTreeMap<String, S>,
    fresh: &mut BTreeMap<String, S>,
    saved_hashes: &BTreeMap<String, String>,
    fresh_hashes: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut notes = Vec::new();

    for (name, state) in saved {
        let key = hash_key(section, &name);

        let Some(slot) = fresh.get_mut(&name) else {
            // Only a ratchet can move to the players: its file is still
            // there, but there is no shared one any more.
            let note = if section == "ratchets" && fresh_hashes.contains_key(&key) {
                format!("{key} is now kept per player, the saved shared {name} is dropped")
            } else {
                format!("{key} is gone, the saved {name} is dropped")
            };
            notes.push(note);
            continue;
        };

        if unchanged(&key, saved_hashes, fresh_hashes) {
            *slot = state;
        } else {
            notes.push(format!(
                "{key} changed since the last save, {name} starts full"
            ));
        }
    }

    notes
}

// `restore_section` for the players: a player's copy of a ratchet comes back
// only if both the player's file and the ratchet's own file are unchanged.
fn restore_players(
    saved: BTreeMap<String, Player>,
    fresh: &mut BTreeMap<String, Player>,
    saved_hashes: &BTreeMap<String, String>,
    fresh_hashes: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut notes = Vec::new();

    for (player, Player { ratchets }) in saved {
        let player_key = hash_key("players", &player);

        let Some(slot) = fresh.get_mut(&player) else {
            notes.push(format!(
                "{player_key} is gone, the saved {player} is dropped"
            ));
            continue;
        };

        for (name, state) in ratchets {
            let Some(copy) = slot.ratchets.get_mut(&name) else {
                notes.push(format!(
                    "{player_key} no longer names {name}, the saved {player}/{name} is dropped"
                ));
                continue;
            };
            let ratchet_key = hash_key("ratchets", &name);
            let changed: Vec<_> = [player_key.as_str(), ratchet_key.as_str()]
                .into_iter()
                .filter(|key| !unchanged(key, saved_hashes, fresh_hashes))
                .collect();

            if changed.is_empty() {
                *copy = state;
            } else {
                notes.push(format!(
                    "{} changed since the last save, {player}/{name} starts as its files have it",
                    changed.join(" and ")
                ));
            }
        }
    }

    notes
}

// Whether the file under `key` is byte for byte what it was at the save.
fn unchanged(
    key: &str,
    saved_hashes: &BTreeMap<String, String>,
    fresh_hashes: &BTreeMap<String, String>,
) -> bool {
    matches!(
        (saved_hashes.get(key), fresh_hashes.get(key)),
        (Some(saved), Some(fresh)) if saved == fresh
    )
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap};

    use rand::SeedableRng;

    use super::*;
    use crate::modules::draw::Draw;

    // Any seed will do: these check what a save keeps, not what was drawn.
    fn rng() -> Generator {
        Generator::seed_from_u64(0)
    }

    fn session() -> SessionFile {
        let bag: Bag<Encounter> = Bag::try_new(
            HashMap::from([
                (Encounter::markup("**common**"), 0.75),
                (Encounter::markup("rare"), 0.25),
            ]),
            None,
            true,
        )
        .unwrap();

        let table: Table<Encounter> = Table::try_new(
            HashMap::from([
                (1..=19, (Encounter::markup("static"), false)),
                (20..=20, (Encounter::markup("*patrol*"), false)),
            ]),
            false,
        )
        .unwrap();

        SessionFile {
            version: 1,
            generator: rng(),
            log: None,
            config_hashes: BTreeMap::from([
                ("bags/artifacts.toml".to_string(), "abc123".to_string()),
                ("tables/rumours.toml".to_string(), "def456".to_string()),
            ]),
            bags: BTreeMap::from([("artifacts".to_string(), bag)]),
            tables: BTreeMap::from([("rumours".to_string(), table)]),
            ratchets: BTreeMap::new(),
            players: BTreeMap::new(),
        }
    }

    #[test]
    fn test_parse_session() {
        let json: String = serde_json::to_string(&session()).unwrap();
        let back: SessionFile = serde_json::from_str(&json).unwrap();

        assert_eq!(back.version, 1);
        assert_eq!(back.config_hashes, session().config_hashes);

        // The bag comes back through try_new: same entries by their source
        // text, the same 3:1 copies, and `unique` kept.
        let bag = &back.bags["artifacts"];
        let texts: BTreeSet<_> = bag
            .distributions
            .keys()
            .map(|e| e.raw_text.as_str())
            .collect();
        assert_eq!(texts, BTreeSet::from(["**common**", "rare"]));
        assert_eq!(bag.remaining(), 4);
        assert!(bag.unique());

        // Ranges survive as their "1-19" / "20" spelling and back.
        let table = &back.tables["rumours"];
        let rows: BTreeSet<_> = table
            .items
            .iter()
            .map(|(range, item)| (*range.start(), *range.end(), item.value.raw_text.as_str()))
            .collect();
        assert_eq!(
            rows,
            BTreeSet::from([(1, 19, "static"), (20, 20, "*patrol*")])
        );
        assert!(!table.unique());
    }

    fn round_trip(session: &SessionFile) -> SessionFile {
        serde_json::from_str(&serde_json::to_string(session).unwrap()).unwrap()
    }

    #[test]
    fn a_depleted_bag_stays_depleted() {
        let mut session = session();
        let bag = session.bags.get_mut("artifacts").unwrap();

        // Unique, so one draw takes every copy of whichever entry came up:
        // 4 copies become 1 (common drawn) or 3 (rare drawn).
        let drawn = bag.draw(&mut rng()).unwrap();
        let left = bag.remaining();
        assert!(left < 4);

        let back = round_trip(&session);
        let bag = &back.bags["artifacts"];

        assert_eq!(bag.remaining(), left);
        assert!(!bag.items.contains(&drawn), "{} came back", drawn.raw_text);
    }

    #[test]
    fn a_used_row_stays_used() {
        let table = Table::try_new(
            HashMap::from([
                (1..=10, (Encounter::markup("first"), false)),
                (11..=20, (Encounter::markup("second"), false)),
            ]),
            true,
        )
        .unwrap();
        let mut session = SessionFile {
            tables: BTreeMap::from([("rumours".to_string(), table)]),
            ..session()
        };

        let drawn = session
            .tables
            .get_mut("rumours")
            .unwrap()
            .draw(&mut rng())
            .unwrap();

        let mut back = round_trip(&session);
        let table = back.tables.get_mut("rumours").unwrap();

        // The row that came up is still used: the only draw left is the other
        // one, and then the table is empty.
        assert_eq!(table.remaining(), 1);
        assert_ne!(
            table.draw(&mut rng()).unwrap(),
            drawn,
            "{} came back available",
            drawn.raw_text
        );
        assert_eq!(table.draw(&mut rng()), None);
    }

    #[test]
    fn a_ratchets_level_and_hits_survive_a_save() {
        let ratchet: Ratchet<Encounter> = serde_json::from_str(
            r#"{
                "level": 4,
                "hits": { "1": 3 },
                "payoff": { "check": {
                    "die": "1d10",
                    "trigger": "at-or-under",
                    "rows": [{ "range": "1-10", "text": "gain Paranoid", "uses": 1 }]
                } }
            }"#,
        )
        .unwrap();
        let session = SessionFile {
            ratchets: BTreeMap::from([("bends".to_string(), ratchet)]),
            ..session()
        };

        let back = round_trip(&session);
        let ratchet = &back.ratchets["bends"];

        assert_eq!(ratchet.level, 4);
        assert_eq!(ratchet.triggered_effects_count, BTreeMap::from([(1, 3)]));
    }

    // -- Restoring over a fresh config ----------------------------------------

    // What a start loads: the session's bag and table as the files say, full,
    // with `hash` as the fingerprint of both files.
    fn fresh(hash: &str) -> Tables {
        let saved = session();
        let hashes = BTreeMap::from([
            ("bags/artifacts.toml".to_string(), hash.to_string()),
            ("tables/rumours.toml".to_string(), hash.to_string()),
        ]);
        Tables {
            bags: saved.bags.clone(),
            tables: saved.tables,
            ratchets: BTreeMap::new(),
            players: BTreeMap::new(),
            hashes,
        }
    }

    // The session after a draw from the bag, saved against `hash`.
    fn played(hash: &str) -> SessionFile {
        let mut tables = fresh(hash);
        tables
            .bags
            .get_mut("artifacts")
            .unwrap()
            .draw(&mut rng())
            .unwrap();

        round_trip(&SessionFile::capture(&tables, &rng()))
    }

    #[test]
    fn an_unchanged_file_gets_its_saved_state_back() {
        let mut tables = fresh("same");

        let notes = played("same").restore(&mut tables);

        assert!(notes.is_empty(), "{notes:?}");
        assert!(tables.bags["artifacts"].remaining() < 4);
    }

    #[test]
    fn an_edited_file_starts_full_and_says_so() {
        let mut tables = fresh("edited");

        let notes = played("before").restore(&mut tables);

        assert_eq!(tables.bags["artifacts"].remaining(), 4);
        assert!(
            notes
                .iter()
                .any(|note| note.contains("bags/artifacts.toml changed")),
            "{notes:?}"
        );
    }

    #[test]
    fn a_file_that_is_gone_drops_its_saved_state() {
        let mut tables = fresh("same");
        tables.bags.clear();

        let notes = played("same").restore(&mut tables);

        assert!(tables.bags.is_empty());
        assert!(
            notes
                .iter()
                .any(|note| note.contains("bags/artifacts.toml is gone")),
            "{notes:?}"
        );
    }

    #[test]
    fn a_new_file_starts_full_without_a_note() {
        let mut tables = fresh("same");
        let mut saved = played("same");
        saved.bags.clear();

        let notes = saved.restore(&mut tables);

        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(tables.bags["artifacts"].remaining(), 4);
    }

    // -- Restoring players ----------------------------------------------------

    // A config where alice has her own copy of the bends, at level 0, with
    // the given fingerprints for her file and the bends' own file.
    fn crewed(player_hash: &str, ratchet_hash: &str) -> Tables {
        let bends: Ratchet<Encounter> = serde_json::from_str(
            r#"{ "payoff": { "check": {
                "die": "1d10",
                "trigger": "at-or-under",
                "rows": [{ "range": "1-10", "text": "gain Paranoid" }]
            } } }"#,
        )
        .unwrap();
        let alice = Player {
            ratchets: BTreeMap::from([("bends".to_string(), bends)]),
        };

        Tables {
            players: BTreeMap::from([("alice".to_string(), alice)]),
            hashes: BTreeMap::from([
                ("players/alice.toml".to_string(), player_hash.to_string()),
                ("ratchets/bends.toml".to_string(), ratchet_hash.to_string()),
            ]),
            ..Tables::default()
        }
    }

    // Alice's bends at level 7, saved when both files were "same".
    fn pushed() -> SessionFile {
        let mut tables = crewed("same", "same");
        let alice = tables.players.get_mut("alice").unwrap();
        alice.ratchets.get_mut("bends").unwrap().level = 7;

        round_trip(&SessionFile::capture(&tables, &rng()))
    }

    #[test]
    fn a_players_copy_comes_back_when_both_its_files_are_unchanged() {
        let mut tables = crewed("same", "same");

        let notes = pushed().restore(&mut tables);

        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(tables.players["alice"].ratchets["bends"].level, 7);
    }

    #[test]
    fn a_players_copy_starts_from_its_files_when_either_has_changed() {
        for (player_hash, ratchet_hash, changed) in [
            ("edited", "same", "players/alice.toml"),
            ("same", "edited", "ratchets/bends.toml"),
        ] {
            let mut tables = crewed(player_hash, ratchet_hash);

            let notes = pushed().restore(&mut tables);

            assert_eq!(tables.players["alice"].ratchets["bends"].level, 0);
            assert!(
                notes
                    .iter()
                    .any(|note| note.contains(&format!("{changed} changed"))),
                "{notes:?}"
            );
        }
    }

    #[test]
    fn a_shared_ratchet_the_players_took_over_is_dropped_with_a_note() {
        let saved = {
            let mut shared = crewed("same", "same");
            let alice = shared.players.remove("alice").unwrap();
            shared.ratchets = alice.ratchets;
            round_trip(&SessionFile::capture(&shared, &rng()))
        };
        let mut tables = crewed("same", "same");

        let notes = saved.restore(&mut tables);

        assert!(tables.ratchets.is_empty());
        assert!(
            notes
                .iter()
                .any(|note| note.contains("ratchets/bends.toml is now kept per player")),
            "{notes:?}"
        );
    }

    #[test]
    fn a_player_whose_file_is_gone_is_dropped_with_a_note() {
        let mut tables = crewed("same", "same");
        tables.players.clear();

        let notes = pushed().restore(&mut tables);

        assert!(tables.players.is_empty());
        assert!(
            notes
                .iter()
                .any(|note| note.contains("players/alice.toml is gone")),
            "{notes:?}"
        );
    }
}
