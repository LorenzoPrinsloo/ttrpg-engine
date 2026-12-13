use std::fmt;
use std::path::PathBuf;

use crate::modules::players::PlayerError;

// A table that could not be loaded. Every message names a path, because the
// point of it is to be able to open the file and fix it.
#[derive(Debug)]
pub enum LoadError {
    NoDirectory {
        tried: Vec<PathBuf>,
    },
    NoTables {
        root: PathBuf,
    },
    Name {
        path: PathBuf,
    },
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    // Boxed: figment's error is large, and every `Result` carrying a
    // `LoadError` would pay for it on the happy path too.
    Config {
        source: Box<figment::Error>,
    },
    Player {
        path: PathBuf,
        source: PlayerError,
    },
    // Files in different sections with one name.
    Duplicate {
        paths: Vec<PathBuf>,
    },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDirectory { tried } => {
                writeln!(f, "no tables directory found, tried:")?;
                for path in tried {
                    writeln!(f, "  {}", path.display())?;
                }
                write!(
                    f,
                    "set MOTHERSHIP_TABLES to a directory holding bags/ and tables/"
                )
            }
            Self::NoTables { root } => {
                write!(
                    f,
                    "{}: no table files in bags/, tables/ or ratchets/",
                    root.display()
                )
            }
            Self::Name { path } => write!(
                f,
                "{}: a table name cannot be empty or contain spaces, it gets typed at the prompt",
                path.display()
            ),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            // figment's message already names the key and the file.
            Self::Config { source } => write!(f, "{source}"),
            Self::Player { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Duplicate { paths } => {
                let listed: Vec<_> = paths
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect();
                write!(
                    f,
                    "{}: one name for more than one file, which the prompt can't tell apart, rename all but one",
                    listed.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for LoadError {}

impl From<figment::Error> for LoadError {
    fn from(source: figment::Error) -> Self {
        Self::Config {
            source: Box::new(source),
        }
    }
}
