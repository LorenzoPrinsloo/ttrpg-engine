pub mod modules;

use rand::SeedableRng;

pub use self::modules::{bags, config, encounters, markup, persistence, shell};

use self::modules::generator::Generator;
use self::persistence::{SessionFile, SessionStore};

// The title, shown when the shell starts. Ends in a newline so a blank line
// separates it from what was loaded.
const SPLASH: &str = "\
▗▄▄▄▖▗▄▄▄▖▗▄▄▖ ▗▄▄▖  ▗▄▄▖    ▗▄▄▄▖▄▄▄▄   ▄ ▄▄▄▄  ▗▞▀▚▖
  █    █  ▐▌ ▐▌▐▌ ▐▌▐▌       ▐▌   █   █  ▄ █   █ ▐▛▀▀▘
  █    █  ▐▛▀▚▖▐▛▀▘ ▐▌▝▜▌    ▐▛▀▀▘█   █  █ █   █ ▝▚▄▄▖
  █    █  ▐▌ ▐▌▐▌   ▝▚▄▞▘    ▐▙▄▄▖    ▗▄▖█
                                     ▐▌ ▐▌
                                      ▝▀▜▌
                                     ▐▙▄▞▘
";

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();

    let Options {
        session: name,
        seed,
        command: args,
    } = match Options::parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };

    let (root, mut loaded) = match config::load() {
        Ok(loaded) => loaded,
        Err(errors) => {
            for error in errors {
                eprintln!("{error}");
            }
            std::process::exit(1);
        }
    };

    // A session that is there but will not load stops the start: carrying on
    // with full tables would overwrite it on the first draw.
    let store = SessionStore::locate().unwrap_or_else(|error| fail(error));
    let original = loaded.clone();
    let saved = store.load(&name).unwrap_or_else(|error| fail(error));

    // A seed only starts a session: reseeding one that has been played would
    // make what it drew impossible to reproduce.
    if seed.is_some() && saved.is_some() {
        eprintln!("cannot seed session {name:?}: it already exists, pick a new --session name");
        std::process::exit(2);
    }

    let generator = match (saved, seed) {
        (Some(mut saved), _) => {
            let generator = saved.generator.take();
            for note in saved.restore(&mut loaded) {
                eprintln!("{note}");
            }
            // A session saved before sessions kept a generator starts a fresh one.
            generator.unwrap_or_else(rand::make_rng)
        }
        (None, Some(seed)) => Generator::seed_from_u64(seed),
        // Seeded by the operating system, so each new session draws differently.
        (None, None) => rand::make_rng(),
    };

    // Only when there is a session to have: a one-shot command should print
    // nothing but its answer.
    if args.is_empty() {
        println!("{SPLASH}");
        println!(
            "{} bags, {} tables, {} ratchets and {} players from {}, session {name:?}",
            loaded.bags.len(),
            loaded.tables.len(),
            loaded.ratchets.len(),
            loaded.players.len(),
            root.display()
        );
    }

    shell::run(
        loaded,
        original,
        generator,
        &args,
        |session: &SessionFile| {
            // Reported but not fatal: the game in front of the user is still
            // fine, and the next save may well succeed.
            if let Err(error) = store.save(&name, session) {
                eprintln!("cannot save the session: {error}");
            }
        },
    );
}

fn fail(error: impl std::fmt::Display) -> ! {
    eprintln!("{error}");
    std::process::exit(1);
}

// What the command line asks for ahead of the command itself.
#[derive(Debug, Eq, PartialEq)]
struct Options {
    session: String,
    seed: Option<u64>,
    command: Vec<String>,
}

// The flags a command line can start with.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Flag {
    Session,
    Seed,
}

impl Options {
    // `--session NAME` picks the session, `default` when absent, and
    // `--seed N` starts a new one from seed `N`. Either can be written
    // `--flag=value`. Only read ahead of the command, so a command's own
    // text can never be taken for them.
    fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut session = None;
        let mut seed = None;
        let mut args = args.into_iter().peekable();

        // Owned, so the flag can be taken off `args` while it is in hand.
        while let Some((flag, written)) = args
            .peek()
            .and_then(|arg| Flag::parse(arg))
            .map(|(flag, written)| (flag, written.map(str::to_string)))
        {
            args.next();
            let value = match written {
                Some(value) => value,
                None => args.next().ok_or_else(|| flag.missing())?,
            };

            match flag {
                Flag::Session => session = Some(value),
                Flag::Seed => {
                    let parsed = value.parse().map_err(|_| {
                        format!("cannot seed the session: {value:?} is not a whole number")
                    })?;
                    seed = Some(parsed);
                }
            }
        }

        let session = session.unwrap_or_else(|| "default".to_string());
        let command = args.collect();
        Ok(Self {
            session,
            seed,
            command,
        })
    }
}

impl Flag {
    // The flag the given `arg` is, as `--seed` or `--seed=7`, with its value
    // when it is written in.
    fn parse(arg: &str) -> Option<(Self, Option<&str>)> {
        let (name, written) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (arg, None),
        };
        let flag = match name {
            "--session" => Self::Session,
            "--seed" => Self::Seed,
            _ => return None,
        };
        Some((flag, written))
    }

    // What to say when the flag ends the line without its value.
    fn missing(self) -> String {
        match self {
            Self::Session => "cannot pick a session: --session needs a name".to_string(),
            Self::Seed => "cannot seed the session: --seed needs a number".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        Options::parse(args.iter().map(|arg| arg.to_string()).collect())
    }

    fn words(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn without_the_flag_the_session_is_default() {
        assert_eq!(
            parse(&["draw", "artifacts"]).unwrap(),
            Options {
                session: "default".to_string(),
                seed: None,
                command: words(&["draw", "artifacts"]),
            }
        );
    }

    #[test]
    fn the_flag_takes_the_next_argument() {
        assert_eq!(
            parse(&["--session", "derelict", "draw", "artifacts"])
                .unwrap()
                .session,
            "derelict"
        );
        assert_eq!(
            parse(&["--session=derelict"]).unwrap(),
            Options {
                session: "derelict".to_string(),
                seed: None,
                command: Vec::new(),
            }
        );
    }

    #[test]
    fn the_flag_is_not_read_out_of_a_command() {
        let options = parse(&["render", "--session", "x"]).unwrap();

        assert_eq!(options.session, "default");
        assert_eq!(options.command, ["render", "--session", "x"]);
    }

    #[test]
    fn the_flag_without_a_name_is_an_error() {
        assert!(parse(&["--session"]).unwrap_err().contains("needs a name"));
    }

    #[test]
    fn a_seed_goes_with_the_session_in_either_order() {
        let expected = Options {
            session: "repro".to_string(),
            seed: Some(42),
            command: words(&["draw", "encounters"]),
        };

        assert_eq!(
            parse(&["--session", "repro", "--seed", "42", "draw", "encounters"]).unwrap(),
            expected
        );
        assert_eq!(
            parse(&["--seed=42", "--session=repro", "draw", "encounters"]).unwrap(),
            expected
        );
    }

    #[test]
    fn a_seed_has_to_be_a_whole_number() {
        assert!(parse(&["--seed"]).unwrap_err().contains("needs a number"));
        let error = parse(&["--seed", "lots"]).unwrap_err();
        assert!(error.contains("\"lots\" is not a whole number"), "{error}");
        assert!(parse(&["--seed", "-1"]).is_err());
    }
}
