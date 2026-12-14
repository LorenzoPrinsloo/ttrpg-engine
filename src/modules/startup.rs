use std::fmt::{self, Display};
use std::path::{Path, PathBuf};

use crate::modules::config::Tables;
use crate::modules::generator::Generator;
use crate::modules::persistence::{
    Checkpoint, Entry, Header, Log, LogFile, PROGRAM, Position, Reason, Segment, SessionFile,
    SessionStore, StoreError,
};
use crate::modules::shell::{self, Diverged};

// A session ready to run.
#[derive(Debug)]
pub(crate) struct Opened {
    pub(crate) current: Tables,
    pub(crate) generator: Generator,
    pub(crate) log: Log,
    // What the user should hear about how the session was found.
    pub(crate) notes: Vec<String>,
}

// Why the session can't carry on in the log on disk, and what to tell the
// user about it.
#[derive(Debug)]
struct Restart {
    reason: Reason,
    note: Option<String>,
}

// A session that can't be opened. Carrying on with a fresh one would
// archive what is there on the first change, out of the user's sight.
#[derive(Debug)]
pub(crate) enum OpenError {
    Store { source: StoreError },
    // A log with no session file, written by another version.
    Program { path: PathBuf, found: String },
    // A log with no session file, written with other config files.
    Config { path: PathBuf },
    // A log with no session file that doesn't replay as it was written.
    Replay { path: PathBuf, source: Diverged },
}

// Opens the session `name` over the given `original` config, from its file
// and its log, as "On start" in docs/design/seeded-sessions.md has it. A new
// session starts from the given `fresh` generator. The log knows the
// checkpoints in every segment, for `rewind` to reach.
pub(crate) fn open(
    store: &SessionStore,
    name: &str,
    original: &Tables,
    fresh: Generator,
) -> Result<Opened, OpenError> {
    let archives = store.archives(name)?;
    let last = archives.last().copied().unwrap_or(0);
    let Opened {
        current,
        generator,
        log,
        notes,
    } = open_segment(store, name, original, fresh, last)?;

    let carrying_on = log.segment().header.segment;
    let (checkpoints, unread) = archived_checkpoints(store, name, &archives, carrying_on);
    let log = log.with_archived(checkpoints);
    let notes = [notes, unread].concat();
    Ok(Opened {
        current,
        generator,
        log,
        notes,
    })
}

// The segment the session carries on in: the one on disk, or a new one.
// `archived` is the highest archived segment.
fn open_segment(
    store: &SessionStore,
    name: &str,
    original: &Tables,
    fresh: Generator,
    archived: u32,
) -> Result<Opened, OpenError> {
    let saved = store.load(name)?;
    let log = store.read_log(name);
    let path = store.log_path(name)?;

    let placed = saved.as_ref().and_then(|saved| saved.log);
    let next = next_segment(archived, placed, &log);

    let Some(saved) = saved else {
        return match log? {
            Some(file) => from_log(file, original, next, path),
            None => Ok(begin(original.clone(), fresh, next, Reason::New)),
        };
    };

    let carried = carry_on(&saved, log, original, next, &path);
    let generator = saved.generator.clone();
    let (current, restored) = {
        let mut current = original.clone();
        let notes = saved.restore(&mut current);
        (current, notes)
    };

    let opened = match carried {
        Ok(opened) => opened,
        Err(Restart { reason, note }) => {
            let notes = note.into_iter().collect();
            Opened {
                notes,
                ..begin(current, generator, next, reason)
            }
        }
    };
    let notes = [restored, opened.notes].concat();
    Ok(Opened { notes, ..opened })
}

// The log on disk, carried on from the given `saved` session file, if it can
// be. Commands the file missed, when the program stopped between writing the
// log and saving, are replayed. `next` is a number past every segment there
// has been.
fn carry_on(
    saved: &SessionFile,
    log: Result<Option<LogFile>, StoreError>,
    original: &Tables,
    next: u32,
    path: &Path,
) -> Result<Opened, Restart> {
    // Saved before sessions kept a log: its first segment starts here.
    let Some(position) = saved.log else {
        return Err(Restart::quietly(Reason::New));
    };
    let LogFile { segment, cut } = match log {
        Ok(Some(file)) => file,
        Ok(None) => return Err(Restart::unusable("it is missing")),
        Err(error) => return Err(Restart::unusable(error)),
    };

    let Header {
        segment: number,
        program,
        reason: _,
        start,
    } = &segment.header;
    let end = segment.entries.len();

    // Replay is only promised within one version, and with the config the
    // segment began with.
    if program != PROGRAM {
        return Err(Restart::quietly(Reason::Version));
    }
    if start.config_hashes != original.hashes {
        return Err(Restart::quietly(Reason::Config));
    }

    if *number != position.segment {
        let saved = position.segment;
        return Err(Restart::unusable(format!(
            "it is segment {number}, the session file is in {saved}"
        )));
    }
    let Some(missed) = segment.entries.get(position.offset..) else {
        let saved = position.offset;
        return Err(Restart::unusable(format!(
            "it ends at {end}, the session file at {saved}"
        )));
    };
    let (current, generator) = shell::replay(saved, original, missed).map_err(Restart::unusable)?;
    let commands = missed
        .iter()
        .filter(|entry| matches!(entry, Entry::Command(_)))
        .count();
    let replayed = match commands {
        0 => None,
        1 => Some("replayed 1 command the last save missed".to_string()),
        count => Some(format!("replayed {count} commands the last save missed")),
    };

    let (log, cut) = resume(segment, cut, next, path);
    let notes = cut.into_iter().chain(replayed).collect();
    Ok(Opened {
        current,
        generator,
        log,
        notes,
    })
}

// A session with a log and no file, as a bug report arrives: rebuilt by
// replaying the log from its start.
fn from_log(
    file: LogFile,
    original: &Tables,
    next: u32,
    path: PathBuf,
) -> Result<Opened, OpenError> {
    let LogFile { segment, cut } = file;
    let Header {
        segment: _,
        program,
        reason: _,
        start,
    } = &segment.header;

    if program != PROGRAM {
        let found = program.clone();
        return Err(OpenError::Program { path, found });
    }
    if start.config_hashes != original.hashes {
        return Err(OpenError::Config { path });
    }

    let replayed = shell::replay(start, original, &segment.entries);
    let (current, generator) = match replayed {
        Ok(replayed) => replayed,
        Err(source) => return Err(OpenError::Replay { path, source }),
    };

    let (log, cut) = resume(segment, cut, next, &path);
    let notes = cut.into_iter().collect();
    Ok(Opened {
        current,
        generator,
        log,
        notes,
    })
}

// The checkpoints in `name`'s archived segments, oldest first. The log on
// disk counts too when the session is `carrying_on` in another segment: the
// first change archives it. An archive that can't be read is left out, with a
// note; a log that can't has had its note already.
fn archived_checkpoints(
    store: &SessionStore,
    name: &str,
    archives: &[u32],
    carrying_on: u32,
) -> (Vec<Checkpoint>, Vec<String>) {
    let mut checkpoints = Vec::new();
    let mut notes = Vec::new();
    for archive in archives {
        match store.read_archive(name, *archive) {
            Ok(file) => checkpoints.extend(file.map(checkpoints_in).unwrap_or_default()),
            Err(error) => notes.push(format!("{error}, so its checkpoints are left out")),
        }
    }

    let replaced = store
        .read_log(name)
        .ok()
        .flatten()
        .filter(|file| file.segment.header.segment != carrying_on);
    checkpoints.extend(replaced.map(checkpoints_in).unwrap_or_default());
    (checkpoints, notes)
}

fn checkpoints_in(file: LogFile) -> Vec<Checkpoint> {
    let LogFile { segment, cut: _ } = file;
    segment
        .entries
        .into_iter()
        .filter_map(Entry::into_checkpoint)
        .collect()
}

// The given `segment` to carry on in, with a note if the last line of its
// file was cut off. Then it is written whole with the next change, so
// nothing is appended to the half line.
fn resume(segment: Segment, cut: bool, next: u32, path: &Path) -> (Log, Option<String>) {
    if !cut {
        return (Log::written(segment, next), None);
    }
    let note = format!(
        "{}: the last line was cut off, and is dropped",
        path.display()
    );
    (Log::unwritten(segment, next), Some(note))
}

// The given `current` and `generator` in a new segment, numbered `number`.
fn begin(current: Tables, generator: Generator, number: u32, reason: Reason) -> Opened {
    let start = SessionFile::capture(&current, &generator);
    let log = Log::begin(number, reason, start);
    Opened {
        current,
        generator,
        log,
        notes: Vec::new(),
    }
}

// A number past every segment there has been: archived, on disk, or named by
// the session file. A log that can't be read is kept the number before it, to
// be archived under (`SessionStore::record`).
fn next_segment(
    archived: u32,
    placed: Option<Position>,
    log: &Result<Option<LogFile>, StoreError>,
) -> u32 {
    let known = archived.max(placed.map_or(0, |position| position.segment));
    match log {
        Ok(Some(file)) => known.max(file.segment.header.segment) + 1,
        Ok(None) => known + 1,
        Err(_) => known + 2,
    }
}

impl From<StoreError> for OpenError {
    fn from(source: StoreError) -> Self {
        Self::Store { source }
    }
}

impl Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store { source } => write!(f, "{source}"),
            Self::Program { path, found } => write!(
                f,
                "{}: written by version {found}, this is {PROGRAM}: open it with that version",
                path.display()
            ),
            Self::Config { path } => write!(
                f,
                "{}: written with other config files than these: open it with the ones it was written with",
                path.display()
            ),
            Self::Replay { path, source } => write!(
                f,
                "{}: cannot open the session from its log: {source}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for OpenError {}

impl Restart {
    // A new segment for the given `reason`, which needs no note: the restore
    // notes already speak for an edited file, and a new version is expected
    // to start one.
    fn quietly(reason: Reason) -> Self {
        Self { reason, note: None }
    }

    // A new segment because the log on disk is no use, for the given `why`.
    // The session file is still fine.
    fn unusable(why: impl Display) -> Self {
        let note = format!("the session's log couldn't be used ({why}), a new one starts here");
        Self {
            reason: Reason::Recovery,
            note: Some(note),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use rand::SeedableRng;

    use super::*;
    use crate::modules::persistence::{Command, Record};

    struct Fixture {
        // Held for its lifetime: the directory goes when it does.
        _dir: tempfile::TempDir,
        store: SessionStore,
        original: Tables,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        Fixture {
            _dir: dir,
            store,
            original: Tables::default(),
        }
    }

    fn rng() -> Generator {
        Generator::seed_from_u64(0)
    }

    // A segment numbered `number` from the given `original`, with `count`
    // commands.
    fn segment(original: &Tables, number: u32, count: usize) -> Segment {
        let mut segment = Segment::new(number, Reason::New, SessionFile::capture(original, &rng()));
        for offset in 1..=count {
            segment
                .entries
                .push(entry(offset, &format!("roll {offset}d6")));
        }
        segment
    }

    // Saves the session file at `position`, and writes `segment` as its log.
    fn played(fixture: &Fixture, position: Option<Position>, segment: Option<&Segment>) {
        let Fixture {
            _dir: _,
            store,
            original,
        } = fixture;
        let file = SessionFile::capture(original, &rng());
        let file = match position {
            Some(position) => file.at(position),
            None => file,
        };
        store.save("game", &file).unwrap();
        if let Some(segment) = segment {
            store.record("game", Record::Segment(segment)).unwrap();
        }
    }

    fn open_game(fixture: &Fixture) -> Opened {
        open(&fixture.store, "game", &fixture.original, rng()).unwrap()
    }

    // An entry with no fingerprint, which no session has: replaying it
    // always differs.
    fn at(segment: u32, offset: usize) -> Position {
        Position { segment, offset }
    }

    fn entry(offset: usize, line: &str) -> Entry {
        let line = line.to_string();
        Entry::Command(Command {
            offset,
            line,
            state: String::new(),
        })
    }

    // Whether the next change writes the whole segment, rather than
    // appending to the file on disk.
    fn unwritten(log: &mut Log) -> bool {
        let (record, _) = log.push("roll 1d6", String::new());
        matches!(record, Record::Segment(_))
    }

    #[test]
    fn a_new_session_begins_its_first_segment_and_writes_nothing() {
        let fixture = fixture();

        let Opened { mut log, notes, .. } = open_game(&fixture);

        assert_eq!(log.segment().header.segment, 1);
        assert_eq!(log.segment().header.reason, Reason::New);
        assert!(notes.is_empty(), "{notes:?}");
        assert!(unwritten(&mut log));
        assert!(!fixture.store.exists("game").unwrap());
    }

    #[test]
    fn a_session_carries_on_in_its_log() {
        let fixture = fixture();
        let segment = segment(&fixture.original, 1, 2);
        played(&fixture, Some(at(1, 2)), Some(&segment));

        let Opened { mut log, notes, .. } = open_game(&fixture);

        assert_eq!(log.segment().next_position(), at(1, 3));
        assert!(notes.is_empty(), "{notes:?}");
        assert!(!unwritten(&mut log));
    }

    #[test]
    fn a_session_saved_before_logs_begins_its_first_segment_quietly() {
        let fixture = fixture();
        played(&fixture, None, None);

        let Opened { log, notes, .. } = open_game(&fixture);

        assert_eq!(log.segment().header.reason, Reason::New);
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn a_log_from_another_version_begins_a_new_segment_past_it() {
        let fixture = fixture();
        let mut segment = segment(&fixture.original, 3, 2);
        segment.header.program = "0.0.0".to_string();
        played(&fixture, Some(at(3, 2)), Some(&segment));

        let Opened { log, notes, .. } = open_game(&fixture);

        assert_eq!(log.segment().header.reason, Reason::Version);
        assert_eq!(log.segment().header.segment, 4);
        assert!(log.segment().entries.is_empty());
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn a_changed_config_begins_a_new_segment() {
        let mut fixture = fixture();
        let segment = segment(&fixture.original, 1, 2);
        played(&fixture, Some(at(1, 2)), Some(&segment));
        let hashes = BTreeMap::from([("bags/loot.toml".to_string(), "abc".to_string())]);
        fixture.original.hashes = hashes;

        let Opened { log, .. } = open_game(&fixture);

        assert_eq!(log.segment().header.reason, Reason::Config);
    }

    #[test]
    fn a_log_that_cannot_be_carried_on_begins_a_new_segment_and_says_why() {
        let behind = segment(&Tables::default(), 1, 1);
        let other = segment(&Tables::default(), 2, 2);
        for (log, why) in [
            (None, "it is missing"),
            (Some(&behind), "it ends at 1, the session file at 2"),
            (Some(&other), "it is segment 2, the session file is in 1"),
        ] {
            let fixture = fixture();
            played(&fixture, Some(at(1, 2)), log);

            let Opened { log, notes, .. } = open_game(&fixture);

            assert_eq!(log.segment().header.reason, Reason::Recovery);
            assert_eq!(
                notes,
                [format!(
                    "the session's log couldn't be used ({why}), a new one starts here"
                )]
            );
        }
    }

    #[test]
    fn a_log_that_cannot_be_read_leaves_a_number_free_for_it() {
        let fixture = fixture();
        played(&fixture, Some(at(1, 2)), None);
        let path = fixture.store.log_path("game").unwrap();
        std::fs::write(&path, "not a log\n").unwrap();

        let Opened { log, notes, .. } = open_game(&fixture);

        assert_eq!(log.segment().header.segment, 3);
        assert!(notes[0].contains("game.log"), "{notes:?}");
    }

    #[test]
    fn a_cut_off_line_is_dropped_and_the_log_written_whole_next() {
        let fixture = fixture();
        let segment = segment(&fixture.original, 1, 2);
        played(&fixture, Some(at(1, 2)), Some(&segment));
        let path = fixture.store.log_path("game").unwrap();
        let mut log = std::fs::read_to_string(&path).unwrap();
        log.push_str(r#"{"offset":3,"comm"#);
        std::fs::write(&path, log).unwrap();

        let Opened { mut log, notes, .. } = open_game(&fixture);

        assert_eq!(log.segment().header.reason, Reason::New);
        assert_eq!(log.segment().entries.len(), 2);
        assert!(notes[0].contains("cut off"), "{notes:?}");
        assert!(unwritten(&mut log));
    }

    #[test]
    fn missed_commands_that_do_not_replay_begin_a_new_segment_and_say_why() {
        let fixture = fixture();
        // Their fingerprints are blank, which no session has.
        let segment = segment(&fixture.original, 1, 2);
        played(&fixture, Some(at(1, 0)), Some(&segment));

        let Opened { log, notes, .. } = open_game(&fixture);

        assert_eq!(log.segment().header.reason, Reason::Recovery);
        assert_eq!(
            notes,
            [
                "the session's log couldn't be used (replay differs from the log at 1 (roll 1d6)), a new one starts here"
            ]
        );
    }

    // Writes `segment` as the session's log, with no session file beside it.
    fn reported(fixture: &Fixture, segment: &Segment) {
        fixture
            .store
            .record("game", Record::Segment(segment))
            .unwrap();
    }

    #[test]
    fn a_log_with_no_session_file_opens_where_it_ends() {
        let fixture = fixture();
        reported(&fixture, &segment(&fixture.original, 4, 0));

        let Opened { mut log, notes, .. } = open_game(&fixture);

        assert_eq!(log.segment().header.segment, 4);
        assert!(notes.is_empty(), "{notes:?}");
        assert!(!unwritten(&mut log));
    }

    #[test]
    fn a_log_with_no_session_file_that_cannot_be_replayed_stops_the_start() {
        let fixture = fixture();
        let mut other_version = segment(&fixture.original, 1, 0);
        other_version.header.program = "0.0.0".to_string();
        let mut other_config = segment(&fixture.original, 1, 0);
        other_config.header.start.config_hashes =
            BTreeMap::from([("bags/loot.toml".to_string(), "abc".to_string())]);
        let unreplayable = segment(&fixture.original, 1, 2);

        for (segment, error) in [
            (other_version, "written by version 0.0.0"),
            (other_config, "written with other config files"),
            (unreplayable, "replay differs from the log at 1 (roll 1d6)"),
        ] {
            reported(&fixture, &segment);

            let opened = open(&fixture.store, "game", &fixture.original, rng());

            let error_text = opened.unwrap_err().to_string();
            assert!(error_text.contains("game.log: "), "{error_text}");
            assert!(error_text.contains(error), "{error_text}");
        }
    }
}
