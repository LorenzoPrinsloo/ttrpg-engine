use std::ffi::OsString;
use std::fmt;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use tempfile::NamedTempFile;

use crate::modules::persistence::log::{Entry, LogError, LogFile, Record, Segment};
use crate::modules::persistence::session::SessionFile;

// Where sessions live on disk: `<name>.json` per game, its log beside it as
// `<name>.log`, and the logs before that as `<name>.<segment>.log`. A name
// can't hold a dot, so these never clash. The directory is handed in rather
// than looked up, so tests can point it anywhere.
pub(crate) struct SessionStore {
    dir: PathBuf,
}

impl SessionStore {
    pub(crate) fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    // The store at `MOTHERSHIP_SESSIONS`, or else in the platform's data
    // directory. Not beside the tables: those are checked in, and a save
    // after every draw would keep the working tree dirty.
    pub(crate) fn locate() -> Result<Self, StoreError> {
        sessions_dir(std::env::var_os("MOTHERSHIP_SESSIONS"), dirs::data_dir()).map(Self::new)
    }

    // The file a session name maps to.
    pub(crate) fn path(&self, name: &str) -> Result<PathBuf, StoreError> {
        self.file(name, "json")
    }

    // The session's current log.
    pub(crate) fn log_path(&self, name: &str) -> Result<PathBuf, StoreError> {
        self.file(name, "log")
    }

    // The session's log for the given `segment`, once another has replaced
    // it.
    fn archive_path(&self, name: &str, segment: u32) -> Result<PathBuf, StoreError> {
        self.file(name, &format!("{segment}.log"))
    }

    // The name becomes part of a path, so only plain names get through:
    // nothing like `../elsewhere`.
    fn file(&self, name: &str, extension: &str) -> Result<PathBuf, StoreError> {
        let plain = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');

        match plain {
            true => Ok(self.dir.join(format!("{name}.{extension}"))),
            false => Err(StoreError::Name {
                name: name.to_string(),
            }),
        }
    }

    // Whether anything has been written for `name`: its file or its log.
    pub(crate) fn exists(&self, name: &str) -> Result<bool, StoreError> {
        for path in [self.path(name)?, self.log_path(name)?] {
            let exists = path.try_exists().map_err(|source| StoreError::Io {
                path: path.clone(),
                source,
            })?;
            if exists {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // `None` when nothing has been saved under `name` yet: the first start of
    // a game, not an error.
    pub(crate) fn load(&self, name: &str) -> Result<Option<SessionFile>, StoreError> {
        let path = self.path(name)?;
        let Some(source) = contents(&path)? else {
            return Ok(None);
        };
        let json = |source| StoreError::Json {
            path: path.clone(),
            source,
        };

        let format: FormatVersion = serde_json::from_str(&source).map_err(json)?;
        if format.version > SessionFile::VERSION {
            return Err(StoreError::Version {
                path: path.clone(),
                found: format.version,
                supported: SessionFile::VERSION,
            });
        }

        serde_json::from_str(&source).map(Some).map_err(json)
    }

    pub(crate) fn save(&self, name: &str, session: &SessionFile) -> Result<PathBuf, StoreError> {
        let path = self.path(name)?;
        let json = serde_json::to_vec_pretty(session).map_err(|source| StoreError::Json {
            path: path.clone(),
            source,
        })?;

        self.replace(&path, &json)?;
        Ok(path)
    }

    // `None` when `name` has no log yet.
    pub(crate) fn read_log(&self, name: &str) -> Result<Option<LogFile>, StoreError> {
        read_segment(self.log_path(name)?)
    }

    // `name`'s archived log for the given `segment`; `None` when there is
    // none.
    pub(crate) fn read_archive(
        &self,
        name: &str,
        segment: u32,
    ) -> Result<Option<LogFile>, StoreError> {
        read_segment(self.archive_path(name, segment)?)
    }

    // The segments `name` has archived logs for, in order.
    pub(crate) fn archives(&self, name: &str) -> Result<Vec<u32>, StoreError> {
        let io = |source| StoreError::Io {
            path: self.dir.clone(),
            source,
        };

        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(io(source)),
        };

        let prefix = format!("{name}.");
        let file_names: Vec<_> = entries
            .map(|entry| entry.map(|entry| entry.file_name()).map_err(io))
            .collect::<Result<_, _>>()?;
        let segments = {
            let mut segments: Vec<_> = file_names
                .iter()
                .filter_map(|file_name| {
                    file_name
                        .to_str()?
                        .strip_prefix(&prefix)?
                        .strip_suffix(".log")?
                        .parse()
                        .ok()
                })
                .collect();
            segments.sort_unstable();
            segments
        };
        Ok(segments)
    }

    // Writes what the given `record` adds to `name`'s log.
    pub(crate) fn record(&self, name: &str, record: Record<'_>) -> Result<(), StoreError> {
        match record {
            Record::Entry(entry) => self.append(name, entry),
            Record::Segment(segment) => self.write_log(name, segment),
        }
    }

    // One line, written and synced before the session file is saved: if the
    // program stops in between, the next start finds the command in the log
    // and replays it.
    fn append(&self, name: &str, entry: &Entry) -> Result<(), StoreError> {
        let path = self.log_path(name)?;
        let io = |source| StoreError::Io {
            path: path.clone(),
            source,
        };
        let line = entry.to_line().map_err(|source| StoreError::Json {
            path: path.clone(),
            source,
        })?;

        // Never created here: a log without its header line can't be read.
        let mut file = OpenOptions::new().append(true).open(&path).map_err(io)?;
        file.write_all(line.as_bytes()).map_err(io)?;
        file.sync_data().map_err(io)?;
        Ok(())
    }

    // The log as the given `segment` has it. A log already there for another
    // segment is archived first, under its own number; one that can't be
    // read under the number before this one's, which `startup` keeps free
    // for it.
    fn write_log(&self, name: &str, segment: &Segment) -> Result<(), StoreError> {
        let path = self.log_path(name)?;
        let number = segment.header.segment;

        let current = match self.read_log(name) {
            Ok(current) => current.map(|current| current.segment.header.segment),
            Err(_) => Some(number.saturating_sub(1)),
        };
        if let Some(current) = current.filter(|current| *current != number) {
            let archive = self.archive_path(name, current)?;
            std::fs::rename(&path, &archive).map_err(|source| StoreError::Io {
                path: archive,
                source,
            })?;
        }

        let lines = segment.to_lines().map_err(|source| StoreError::Json {
            path: path.clone(),
            source,
        })?;

        self.replace(&path, lines.as_bytes())?;
        Ok(())
    }

    // Written to a temporary file beside the real one, flushed to disk, then
    // renamed over it. The rename is atomic, so a write that fails part-way
    // leaves the previous file intact rather than a truncated one.
    fn replace(&self, path: &Path, contents: &[u8]) -> Result<(), StoreError> {
        let io = |source| StoreError::Io {
            path: path.to_path_buf(),
            source,
        };

        std::fs::create_dir_all(&self.dir).map_err(io)?;

        // Same directory as the target: a rename across filesystems is a copy,
        // and no longer atomic.
        let mut file = NamedTempFile::new_in(&self.dir).map_err(io)?;
        file.write_all(contents).map_err(io)?;
        file.as_file().sync_all().map_err(io)?;
        file.persist(path).map_err(|failed| io(failed.error))?;
        Ok(())
    }
}

// The text of the file at `path`, `None` when there is no file yet: a new
// session, not an error.
// The log at the given `path`, current or archived; `None` when there is
// none.
fn read_segment(path: PathBuf) -> Result<Option<LogFile>, StoreError> {
    let Some(text) = contents(&path)? else {
        return Ok(None);
    };

    LogFile::parse(&text)
        .map(Some)
        .map_err(|source| StoreError::Log { path, source })
}

fn contents(path: &Path) -> Result<Option<String>, StoreError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(source) => Err(StoreError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

// Pure, so the order can be tested without touching the environment. An
// override is taken as given, like `MOTHERSHIP_TABLES`.
fn sessions_dir(from_env: Option<OsString>, data: Option<PathBuf>) -> Result<PathBuf, StoreError> {
    match (from_env, data) {
        (Some(from_env), _) => Ok(PathBuf::from(from_env)),
        (None, Some(data)) => Ok(data.join("ttrpg-engine").join("sessions")),
        (None, None) => Err(StoreError::NoDirectory),
    }
}

// Just the version of a session file, read before the rest. Unknown fields
// are ignored, so a file from a newer build would otherwise load with its new
// data quietly dropped, and the next save would erase it.
#[derive(Deserialize)]
struct FormatVersion {
    version: u32,
}

// A session that could not be saved or loaded. Like `LoadError`, every
// message that concerns a file starts with its path.
#[derive(Debug)]
pub(crate) enum StoreError {
    NoDirectory,
    Name {
        name: String,
    },
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    Log {
        path: PathBuf,
        source: LogError,
    },
    Version {
        path: PathBuf,
        found: u32,
        supported: u32,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDirectory => write!(
                f,
                "cannot find a data directory to keep sessions in, set MOTHERSHIP_SESSIONS to one"
            ),
            Self::Name { name } => write!(
                f,
                "{name:?} is not a session name, use letters, digits, `-` and `_`"
            ),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            // serde_json's message already carries the line and column.
            Self::Json { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Log { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Version {
                path,
                found,
                supported,
            } => write!(
                f,
                "{}: saved by a newer version (format {found}, this one reads up to {supported})",
                path.display()
            ),
        }
    }
}

impl std::error::Error for StoreError {}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use super::*;
    use crate::modules::persistence::log::{Command, Log, Reason};

    fn session(version: u32) -> SessionFile {
        let key = "bags/artifacts.toml".to_string();
        let config_hashes = BTreeMap::from([(key, "abc123".to_string())]);
        SessionFile {
            version,
            generator: rand::make_rng(),
            log: None,
            config_hashes,
            bags: BTreeMap::new(),
            tables: BTreeMap::new(),
            ratchets: BTreeMap::new(),
            players: BTreeMap::new(),
        }
    }

    fn read(path: &Path) -> SessionFile {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    // A segment numbered `number` with the given `commands`.
    fn segment(number: u32, commands: &[&str]) -> Segment {
        let mut segment = Segment::new(number, Reason::New, session(SessionFile::VERSION));
        for command in commands {
            let entry = entry(segment.next_position().offset, command);
            segment.entries.push(entry);
        }
        segment
    }

    // An entry with no fingerprint: these check what the store writes, not
    // what replays.
    fn entry(offset: usize, line: &str) -> Entry {
        let line = line.to_string();
        Entry::Command(Command {
            offset,
            line,
            state: String::new(),
        })
    }

    fn commands(store: &SessionStore, name: &str) -> Vec<String> {
        let file = store.read_log(name).unwrap().unwrap();
        file.segment
            .entries
            .into_iter()
            .map(|entry| match entry {
                Entry::Command(command) => command.line,
                Entry::Checkpoint(checkpoint) => checkpoint.name,
            })
            .collect()
    }

    #[test]
    fn a_session_with_no_log_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());

        assert!(store.read_log("game").unwrap().is_none());
        assert!(!store.exists("game").unwrap());
    }

    #[test]
    fn a_segment_is_written_whole_and_entries_appended_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        let mut log = Log::unwritten(segment(1, &[]), 2);

        let (record, _) = log.push("roll 1d6", String::new());
        store.record("game", record).unwrap();
        let (record, _) = log.push("roll 2d6", String::new());
        store.record("game", record).unwrap();

        assert_eq!(commands(&store, "game"), ["roll 1d6", "roll 2d6"]);
        assert!(store.exists("game").unwrap());
    }

    #[test]
    fn an_entry_is_never_appended_to_a_log_that_is_not_there() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        let mut log = Log::written(segment(1, &[]), 2);

        let (record, _) = log.push("roll 1d6", String::new());
        let error = store.record("game", record).unwrap_err().to_string();

        assert!(error.contains("game.log"), "{error}");
        assert!(store.read_log("game").unwrap().is_none());
    }

    #[test]
    fn a_new_segment_archives_the_last_under_its_number() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        store
            .record("game", Record::Segment(&segment(3, &["draw loot"])))
            .unwrap();

        store
            .record("game", Record::Segment(&segment(4, &["roll 1d6"])))
            .unwrap();

        let archived = std::fs::read_to_string(dir.path().join("game.3.log")).unwrap();
        assert!(archived.contains("draw loot"), "{archived}");
        assert_eq!(commands(&store, "game"), ["roll 1d6"]);
        assert_eq!(store.archives("game").unwrap(), [3]);
        let archive = store.read_archive("game", 3).unwrap().unwrap();
        assert_eq!(archive.segment.entries, [entry(1, "draw loot")]);
    }

    #[test]
    fn the_same_segment_written_again_replaces_it_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        store
            .record("game", Record::Segment(&segment(3, &["draw loot"])))
            .unwrap();

        store
            .record(
                "game",
                Record::Segment(&segment(3, &["draw loot", "roll 1d6"])),
            )
            .unwrap();

        assert_eq!(commands(&store, "game"), ["draw loot", "roll 1d6"]);
        assert!(store.archives("game").unwrap().is_empty());
    }

    #[test]
    fn a_log_that_cannot_be_read_is_archived_under_the_number_before() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        std::fs::write(dir.path().join("game.log"), "not a log\n").unwrap();

        store
            .record("game", Record::Segment(&segment(5, &[])))
            .unwrap();

        let archived = std::fs::read_to_string(dir.path().join("game.4.log")).unwrap();
        assert_eq!(archived, "not a log\n");
    }

    #[test]
    fn only_this_sessions_archives_count_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        for file in [
            "game.2.log",
            "game.10.log",
            "other.40.log",
            "game.log",
            "game.json",
        ] {
            std::fs::write(dir.path().join(file), "").unwrap();
        }

        assert_eq!(store.archives("game").unwrap(), [2, 10]);
        assert!(store.archives("new").unwrap().is_empty());
    }

    #[test]
    fn a_session_is_saved_under_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());

        let path = store.save("game-1", &session(1)).unwrap();

        assert_eq!(path, dir.path().join("game-1.json"));
        assert_eq!(read(&path).config_hashes, session(1).config_hashes);
    }

    #[test]
    fn saving_again_replaces_the_previous_save() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());

        store.save("game", &session(1)).unwrap();
        let path = store.save("game", &session(2)).unwrap();

        assert_eq!(read(&path).version, 2);
    }

    #[test]
    fn a_missing_directory_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().join("sessions"));

        let path = store.save("game", &session(1)).unwrap();

        assert!(path.is_file());
    }

    #[test]
    fn no_temporary_file_is_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());

        store.save("game", &session(1)).unwrap();
        store.save("game", &session(2)).unwrap();

        let files: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(files, ["game.json"]);
    }

    #[test]
    fn names_that_would_escape_the_directory_are_rejected() {
        let store = SessionStore::new("/sessions");

        for name in ["", "../game", "a/b", "game.json", "my game"] {
            let error = store.path(name).err().unwrap();
            assert!(
                error.to_string().contains("not a session name"),
                "{name:?}: {error}"
            );
        }
    }

    #[test]
    fn a_saved_session_loads_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());

        store.save("game", &session(1)).unwrap();
        let loaded = store.load("game").unwrap().unwrap();

        assert_eq!(loaded.version, 1);
        assert_eq!(loaded.config_hashes, session(1).config_hashes);
    }

    #[test]
    fn a_session_never_saved_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().join("sessions"));

        assert!(store.load("game").unwrap().is_none());
    }

    #[test]
    fn a_broken_file_names_the_path_and_the_line() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        std::fs::write(
            dir.path().join("game.json"),
            "{\n  \"version\": 1,\n  \"bags\": {\n}",
        )
        .unwrap();

        let error = store.load("game").err().unwrap().to_string();

        assert!(error.contains("game.json"), "{error}");
        assert!(error.contains("line"), "{error}");
    }

    #[test]
    fn a_session_from_a_newer_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        store
            .save("game", &session(SessionFile::VERSION + 1))
            .unwrap();

        let error = store.load("game").err().unwrap().to_string();

        assert!(error.contains("newer version"), "{error}");
        assert!(
            error.contains(&format!("format {}", SessionFile::VERSION + 1)),
            "{error}"
        );
    }

    #[test]
    fn the_override_wins_over_the_data_directory() {
        let dir = sessions_dir(Some("/games".into()), Some("/data".into())).unwrap();

        assert_eq!(dir, Path::new("/games"));
    }

    #[test]
    fn sessions_default_to_their_own_folder_in_the_data_directory() {
        let dir = sessions_dir(None, Some("/data".into())).unwrap();

        assert_eq!(dir, Path::new("/data/ttrpg-engine/sessions"));
    }

    #[test]
    fn with_nowhere_to_go_the_error_names_the_override() {
        let error = sessions_dir(None, None).err().unwrap().to_string();

        assert!(error.contains("MOTHERSHIP_SESSIONS"), "{error}");
    }

    #[test]
    fn loading_checks_the_name_too() {
        let store = SessionStore::new("/sessions");

        let error = store.load("../game").err().unwrap().to_string();

        assert!(error.contains("not a session name"), "{error}");
    }
}
