pub mod modules;

pub use self::modules::{bags, config, encounters, markup, persistence, shell};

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

    let (name, args) = match split_session(args) {
        Ok(split) => split,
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
    match store.load(&name) {
        Ok(Some(saved)) => {
            for note in saved.restore(&mut loaded) {
                eprintln!("{note}");
            }
        }
        Ok(None) => {}
        Err(error) => fail(error),
    }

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

    // Seeded by the operating system, so each run draws differently.
    let generator = rand::make_rng();

    shell::run(loaded, original, generator, &args, |current| {
        // Reported but not fatal: the game in front of the user is still
        // fine, and the next save may well succeed.
        let session = SessionFile::capture(current);
        if let Err(error) = store.save(&name, &session) {
            eprintln!("cannot save the session: {error}");
        }
    });
}

fn fail(error: impl std::fmt::Display) -> ! {
    eprintln!("{error}");
    std::process::exit(1);
}

// `--session NAME` (or `--session=NAME`) picks the session, `default` when
// absent. Only read ahead of the command, so a command's own text can never
// be taken for it.
fn split_session(args: Vec<String>) -> Result<(String, Vec<String>), String> {
    let Some(first) = args.first() else {
        return Ok(("default".to_string(), args));
    };

    if first == "--session" {
        let name = args
            .get(1)
            .ok_or("cannot pick a session: --session needs a name")?;
        return Ok((name.clone(), args[2..].to_vec()));
    }

    match first.strip_prefix("--session=") {
        Some(name) => Ok((name.to_string(), args[1..].to_vec())),
        None => Ok(("default".to_string(), args)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(args: &[&str]) -> Result<(String, Vec<String>), String> {
        split_session(args.iter().map(|arg| arg.to_string()).collect())
    }

    #[test]
    fn without_the_flag_the_session_is_default() {
        assert_eq!(
            split(&["draw", "artifacts"]).unwrap(),
            (
                "default".to_string(),
                vec!["draw".to_string(), "artifacts".to_string()]
            )
        );
    }

    #[test]
    fn the_flag_takes_the_next_argument() {
        assert_eq!(
            split(&["--session", "derelict", "draw", "artifacts"])
                .unwrap()
                .0,
            "derelict"
        );
        assert_eq!(
            split(&["--session=derelict"]).unwrap(),
            ("derelict".to_string(), vec![])
        );
    }

    #[test]
    fn the_flag_is_not_read_out_of_a_command() {
        let (name, args) = split(&["render", "--session", "x"]).unwrap();

        assert_eq!(name, "default");
        assert_eq!(args, ["render", "--session", "x"]);
    }

    #[test]
    fn the_flag_without_a_name_is_an_error() {
        assert!(split(&["--session"]).unwrap_err().contains("needs a name"));
    }
}
