use std::fmt;

use serde::{Deserialize, Serialize};

use crate::modules::persistence::session::SessionFile;

// The version of the program writing a segment. Replay is only promised
// within one version: another may roll a different number of dice for the
// same command (docs/adr/0001-seeded-sessions-with-a-command-log.md).
pub(crate) const PROGRAM: &str = env!("CARGO_PKG_VERSION");

// One log: the session as it began, then each command that changed it.
#[derive(Clone, Debug)]
pub(crate) struct Segment {
    pub(crate) header: Header,
    pub(crate) entries: Vec<Entry>,
}

// The first line of a log.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Header {
    pub(crate) segment: u32,
    pub(crate) program: String,
    pub(crate) reason: Reason,
    // The whole session as the segment began, so it can be replayed on its
    // own.
    pub(crate) start: SessionFile,
}

// Why a segment began.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Reason {
    // The session is new, or was saved before sessions kept a log.
    New,
    // The last segment was written by another version of the program.
    Version,
    // A config file changed since the last segment began.
    Config,
    // The last segment could not be carried on from the session file.
    Recovery,
    // A `rewind`.
    Rewind,
}

// One command that changed the session.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub(crate) struct Entry {
    // 1 for the segment's first command.
    pub(crate) offset: usize,
    // As typed, trimmed.
    pub(crate) command: String,
    // The fingerprint of the session the command left, for replay to check
    // its own against.
    pub(crate) state: String,
}

// Where a saved session is in its log: just after `offset` in `segment`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub(crate) struct Position {
    pub(crate) segment: u32,
    pub(crate) offset: usize,
}

// A log as read from its file.
#[derive(Clone, Debug)]
pub(crate) struct LogFile {
    pub(crate) segment: Segment,
    // Whether the last line was cut off, by a crash while it was written,
    // and dropped. The file needs writing whole before anything is appended.
    pub(crate) cut: bool,
}

// The segment a session is adding to.
#[derive(Clone, Debug)]
pub(crate) struct Log {
    segment: Segment,
    // A number past every segment there has been, for the next one to begin
    // with. Not the segment's own number plus one: an archived segment
    // copied back in as the log has later ones beside it.
    next: u32,
    // Whether the file on disk is not this segment as it stands, so the next
    // change has to write it whole rather than append.
    unwritten: bool,
}

// What one change adds to the log on disk.
#[derive(Copy, Clone, Debug)]
pub(crate) enum Record<'log> {
    // Appended to the log.
    Entry(&'log Entry),
    // Written whole, in place of the log.
    Segment(&'log Segment),
}

// A log that can't be read.
#[derive(Debug)]
pub(crate) enum LogError {
    Empty,
    Json { source: serde_json::Error },
    Offset { found: usize, expected: usize },
}

impl Segment {
    // A segment with no commands yet, beginning from the given `start`.
    pub(crate) fn new(segment: u32, reason: Reason, start: SessionFile) -> Self {
        let program = PROGRAM.to_string();
        let header = Header {
            segment,
            program,
            reason,
            start,
        };
        Self {
            header,
            entries: Vec::new(),
        }
    }

    // As the log's file has it: the header, then an entry a line.
    pub(crate) fn to_lines(&self) -> Result<String, serde_json::Error> {
        let Self { header, entries } = self;
        let header = serde_json::to_string(header).map(|json| json + "\n");
        std::iter::once(header)
            .chain(entries.iter().map(Entry::to_line))
            .collect()
    }

    // Where the next command's entry goes.
    pub(crate) fn next_position(&self) -> Position {
        let Self { header, entries } = self;
        let offset = entries.len() + 1;
        Position {
            segment: header.segment,
            offset,
        }
    }
}

impl Entry {
    // As a line of the log's file.
    pub(crate) fn to_line(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self).map(|json| json + "\n")
    }
}

impl LogFile {
    // Read from the given `text`, a log as written: a header line, then an
    // entry a line. A last line with no newline was cut off part-way.
    pub(crate) fn parse(text: &str) -> Result<Self, LogError> {
        let (whole, cut) = match text.rfind('\n') {
            Some(end) => (&text[..=end], end + 1 < text.len()),
            None => ("", !text.is_empty()),
        };
        if whole.trim().is_empty() {
            return Err(LogError::Empty);
        }

        // One value after another rather than line by line, so serde's
        // errors give the line in the file rather than in the line.
        let mut values = serde_json::Deserializer::from_str(whole);
        let header =
            Header::deserialize(&mut values).map_err(|source| LogError::Json { source })?;
        let entries: Vec<Entry> = values
            .into_iter()
            .collect::<Result<_, _>>()
            .map_err(|source| LogError::Json { source })?;

        // Numbered from 1 with no gaps, or an entry went missing, or the
        // file was put together by hand.
        let misplaced = entries
            .iter()
            .zip(1..)
            .find(|(entry, expected)| entry.offset != *expected);
        if let Some((entry, expected)) = misplaced {
            return Err(LogError::Offset {
                found: entry.offset,
                expected,
            });
        }

        let segment = Segment { header, entries };
        Ok(Self { segment, cut })
    }
}

impl Log {
    // A segment as its file has it: the next change is appended. `next` is
    // a number past every segment there has been.
    pub(crate) fn written(segment: Segment, next: u32) -> Self {
        Self {
            segment,
            next,
            unwritten: false,
        }
    }

    // A segment that isn't on disk as it stands, begun this run or read from
    // a cut-off file: the next change writes it whole. Waiting for one means
    // a session that is only looked at writes nothing.
    pub(crate) fn unwritten(segment: Segment, next: u32) -> Self {
        Self {
            segment,
            next,
            unwritten: true,
        }
    }

    // A new segment, numbered `number`, beginning from `start`. Nothing is
    // written until something changes.
    pub(crate) fn begin(number: u32, reason: Reason, start: SessionFile) -> Self {
        let segment = Segment::new(number, reason, start);
        Self::unwritten(segment, number + 1)
    }

    pub(crate) fn segment(&self) -> &Segment {
        &self.segment
    }

    // Goes back to just after `offset`: a new segment from the same start,
    // with the commands up to there, written whole. The one it replaces is
    // archived as it is on disk. Gives where the session now is.
    pub(crate) fn rewind(&mut self, offset: usize) -> (Record<'_>, Position) {
        let Self {
            segment,
            next,
            unwritten,
        } = self;
        segment.entries.truncate(offset);
        segment.header.segment = *next;
        segment.header.reason = Reason::Rewind;
        *next += 1;
        *unwritten = false;

        let position = Position {
            segment: segment.header.segment,
            offset,
        };
        (Record::Segment(segment), position)
    }

    // Adds the given `command`, which left the session with fingerprint
    // `state`, as the next entry. Says what has to be written for it, and
    // where the session now is.
    pub(crate) fn push(&mut self, command: &str, state: String) -> (Record<'_>, Position) {
        let Self {
            segment,
            next: _,
            unwritten,
        } = self;
        let position = segment.next_position();
        let offset = position.offset;
        let command = command.to_string();
        segment.entries.push(Entry {
            offset,
            command,
            state,
        });

        let record = if std::mem::take(unwritten) {
            Record::Segment(segment)
        } else {
            let pushed = segment
                .entries
                .last()
                .expect("internal error: an entry was just pushed");
            Record::Entry(pushed)
        };
        (record, position)
    }
}

impl fmt::Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "the log is empty"),
            // serde_json's message already carries the line and column.
            Self::Json { source } => write!(f, "{source}"),
            Self::Offset { found, expected } => {
                write!(f, "expected offset {expected}, found {found}")
            }
        }
    }
}

impl std::error::Error for LogError {}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;

    use super::*;
    use crate::modules::config::Tables;
    use crate::modules::generator::Generator;

    fn segment() -> Segment {
        let start = SessionFile::capture(&Tables::default(), &Generator::seed_from_u64(0));
        let mut segment = Segment::new(3, Reason::Version, start);
        segment.entries = ["draw encounters 3", "push */bends"]
            .into_iter()
            .zip(1..)
            .map(|(command, offset)| entry(offset, command))
            .collect();
        segment
    }

    fn entry(offset: usize, command: &str) -> Entry {
        let command = command.to_string();
        let state = format!("{offset:016x}");
        Entry {
            offset,
            command,
            state,
        }
    }

    fn lines(segment: &Segment) -> String {
        segment.to_lines().unwrap()
    }

    #[test]
    fn a_log_reads_back_as_it_was_written() {
        let written = segment();

        let LogFile { segment, cut } = LogFile::parse(&lines(&written)).unwrap();

        assert!(!cut);
        assert_eq!(segment.header.segment, 3);
        assert_eq!(segment.header.reason, Reason::Version);
        assert_eq!(segment.entries, written.entries);
    }

    #[test]
    fn the_reason_is_written_in_kebab_case() {
        let text = lines(&segment());

        assert!(text.contains(r#""reason":"version""#), "{text}");
    }

    #[test]
    fn a_cut_off_last_line_is_dropped_and_said_so() {
        let text = lines(&segment());
        let cut_off = &text[..text.len() - 10];

        let LogFile { segment, cut } = LogFile::parse(cut_off).unwrap();

        assert!(cut);
        assert_eq!(segment.entries.len(), 1);
    }

    #[test]
    fn a_log_with_no_whole_line_is_empty() {
        let text = lines(&segment());

        for broken in ["", "\n", &text[..20]] {
            let error = LogFile::parse(broken).unwrap_err();
            assert!(matches!(error, LogError::Empty), "{broken:?}: {error}");
        }
    }

    #[test]
    fn a_broken_line_names_its_line() {
        let text = lines(&segment()).replace(r#"{"offset":2"#, r#"{"offset":"#);

        let error = LogFile::parse(&text).unwrap_err().to_string();

        assert!(error.contains("line 3"), "{error}");
    }

    #[test]
    fn a_missing_entry_is_an_error() {
        let mut written = segment();
        written.entries.remove(0);

        let error = LogFile::parse(&lines(&written)).unwrap_err().to_string();

        assert_eq!(error, "expected offset 1, found 2");
    }

    #[test]
    fn the_first_change_writes_a_new_segment_whole_and_the_next_appends() {
        let mut log = Log::begin(1, Reason::New, segment().header.start);

        let (first, _) = log.push("roll 1d6", String::new());
        assert!(matches!(first, Record::Segment(segment) if segment.entries.len() == 1));
        let (second, position) = log.push("roll 1d6", String::new());
        assert!(matches!(second, Record::Entry(Entry { offset: 2, .. })));
        assert_eq!(
            position,
            Position {
                segment: 1,
                offset: 2
            }
        );
    }

    #[test]
    fn a_rewind_keeps_the_commands_up_to_its_offset_in_a_segment_past_every_other() {
        // Segment 3, copied back in beside archives up to 6.
        let mut log = Log::written(segment(), 7);

        let (Record::Segment(rewound), position) = log.rewind(1) else {
            panic!("a rewind writes its segment whole");
        };
        assert_eq!(rewound.header.segment, 7);
        assert_eq!(rewound.header.reason, Reason::Rewind);
        assert_eq!(rewound.entries, [entry(1, "draw encounters 3")]);
        assert_eq!(
            position,
            Position {
                segment: 7,
                offset: 1
            }
        );

        let (Record::Segment(again), _) = log.rewind(0) else {
            panic!("a rewind writes its segment whole");
        };
        assert_eq!(again.header.segment, 8);
    }
}
