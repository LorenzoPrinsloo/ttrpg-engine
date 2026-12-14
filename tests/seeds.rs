// The binary end to end with seeds: the same seed gives the same game, and a
// restart carries on where the generator got to.
use std::path::Path;
use std::process::{Command, Output};

// Draws that depend on every source of randomness: which marble, which row,
// and the dice in the text.
const LOOT: &str = "[[items]]\nratio = 0.5\ntext = 'a flare'\n\
    [[items]]\nratio = 0.3\ntext = '[1d10] credits'\n\
    [[items]]\nratio = 0.2\ntext = 'a pistol'\n";
const DECK: &str = "[[rows]]\nrange = '1-30'\ntext = '[2d6] rats'\n\
    [[rows]]\nrange = '31-60'\ntext = 'a derelict'\n\
    [[rows]]\nrange = '61-100'\ntext = 'silence for [1d100] hours'\n";

// The commands a game runs, one process each, as someone at the table would.
const GAME: [&[&str]; 5] = [
    &["draw", "loot", "3"],
    &["draw", "deck", "2"],
    &["roll", "3d6"],
    &["draw", "deck"],
    &["draw", "loot", "2"],
];

fn setup() -> tempfile::TempDir {
    let config = tempfile::tempdir().unwrap();
    for (dir, file, text) in [("bags", "loot.toml", LOOT), ("tables", "deck.toml", DECK)] {
        std::fs::create_dir_all(config.path().join(dir)).unwrap();
        std::fs::write(config.path().join(dir).join(file), text).unwrap();
    }
    config
}

fn launch(config: &Path, sessions: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ttrpg-engine"))
        .args(args)
        .env("MOTHERSHIP_TABLES", config)
        .env("MOTHERSHIP_SESSIONS", sessions)
        .output()
        .unwrap()
}

fn run(config: &Path, sessions: &Path, args: &[&str]) -> String {
    let output = launch(config, sessions, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

// What each command of `GAME` printed, in a new session `name` started from
// the given `seed`.
fn play(config: &Path, sessions: &Path, name: &str, seed: &str) -> Vec<String> {
    let mut printed = Vec::new();
    for (index, command) in GAME.iter().enumerate() {
        let mut args = vec!["--session", name];
        // Only the first command seeds: after it, the session exists.
        if index == 0 {
            args.extend(["--seed", seed]);
        }
        args.extend(*command);
        printed.push(run(config, sessions, &args));
    }
    printed
}

#[test]
fn the_same_seed_plays_the_same_game() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();

    let first = play(config.path(), sessions.path(), "first", "42");
    let second = play(config.path(), sessions.path(), "second", "42");
    let other = play(config.path(), sessions.path(), "other", "43");

    assert_eq!(first, second);
    assert_ne!(first, other);
}

#[test]
fn a_seed_cannot_restart_a_session_that_exists() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    run(
        config.path(),
        sessions.path(),
        &["--session", "derelict", "draw", "loot"],
    );
    let saved = std::fs::read(sessions.path().join("derelict.json")).unwrap();

    let output = launch(
        config.path(),
        sessions.path(),
        &["--session", "derelict", "--seed", "42", "draw", "loot"],
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("\"derelict\""), "{stderr}");
    assert!(output.stdout.is_empty());
    assert_eq!(
        std::fs::read(sessions.path().join("derelict.json")).unwrap(),
        saved
    );
}

#[test]
fn a_restart_carries_on_where_the_generator_got_to() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();

    // One process per command, so the generator goes through a save and a
    // load between each.
    let restarted = play(config.path(), sessions.path(), "restarted", "7");

    // The same commands in a single run, fed to the prompt.
    let mut shell = Command::new(env!("CARGO_BIN_EXE_ttrpg-engine"))
        .args(["--session", "single", "--seed", "7"])
        .env("MOTHERSHIP_TABLES", config.path())
        .env("MOTHERSHIP_SESSIONS", sessions.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let typed: String = GAME
        .iter()
        .map(|command| format!("{}\n", command.join(" ")))
        .collect();
    std::io::Write::write_all(&mut shell.stdin.take().unwrap(), typed.as_bytes()).unwrap();
    let output = shell.wait_with_output().unwrap();
    let transcript = String::from_utf8_lossy(&output.stdout);

    // Each one-shot answer turns up, in order, in the single run's transcript.
    let mut rest = transcript.as_ref();
    for answer in &restarted {
        let at = rest
            .find(answer.as_str())
            .unwrap_or_else(|| panic!("{answer:?} is not in what is left of\n{rest}"));
        rest = &rest[at + answer.len()..];
    }
}

#[test]
fn a_session_saved_before_seeds_still_loads() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    // Format 2: everything a session had then, and no generator.
    std::fs::write(
        sessions.path().join("old.json"),
        r#"{"version": 2, "config_hashes": {}, "bags": {}, "tables": {}}"#,
    )
    .unwrap();

    run(
        config.path(),
        sessions.path(),
        &["--session", "old", "draw", "loot"],
    );

    let saved = std::fs::read_to_string(sessions.path().join("old.json")).unwrap();
    assert!(saved.contains("\"version\": 3"), "{saved}");
    assert!(saved.contains("\"generator\""), "{saved}");
}
