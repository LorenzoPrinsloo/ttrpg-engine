// The binary end to end with seeded sessions and the command log: the same
// seed gives the same game, a restart carries on where the generator got
// to, and the log records what changed and begins anew when it must.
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
// A d4 never reaches level 10, so a check is always safe.
const BENDS: &str = "level = 10\n\
    [payoff.check]\ndie = '1d4'\ntrigger = 'at-or-over'\n\
    [[payoff.check.rows]]\nrange = '1-10'\ntext = 'gain Paranoid'\n";

fn setup() -> tempfile::TempDir {
    let config = tempfile::tempdir().unwrap();
    for (dir, file, text) in [
        ("bags", "loot.toml", LOOT),
        ("tables", "deck.toml", DECK),
        ("ratchets", "bends.toml", BENDS),
    ] {
        std::fs::create_dir_all(config.path().join(dir)).unwrap();
        std::fs::write(config.path().join(dir).join(file), text).unwrap();
    }
    config
}

// The binary, pointed at the given `config` and `sessions` directories.
fn binary(config: &Path, sessions: &Path) -> Command {
    let mut binary = Command::new(env!("CARGO_BIN_EXE_ttrpg-engine"));
    binary
        .env("MOTHERSHIP_TABLES", config)
        .env("MOTHERSHIP_SESSIONS", sessions);
    binary
}

fn launch(config: &Path, sessions: &Path, args: &[&str]) -> Output {
    binary(config, sessions).args(args).output().unwrap()
}

// What the given one-shot command printed on stdout, having checked it
// succeeded.
fn run(config: &Path, sessions: &Path, args: &[&str]) -> String {
    let output = launch(config, sessions, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

// The commands a game runs, one process each, as someone at the table would.
const GAME: [&str; 5] = [
    "draw loot 3",
    "draw deck 2",
    "roll 3d6",
    "draw deck",
    "draw loot 2",
];

// What each of the given `commands` printed, run one process each in a new
// session `name` started from the given `seed`.
fn play(config: &Path, sessions: &Path, name: &str, seed: &str, commands: &[&str]) -> Vec<String> {
    commands
        .iter()
        .enumerate()
        .map(|(index, command)| {
            let mut args = vec!["--session", name];
            // Only the first command seeds: after it, the session exists.
            if index == 0 {
                args.extend(["--seed", seed]);
            }
            args.extend(command.split(' '));
            run(config, sessions, &args)
        })
        .collect()
}

#[test]
fn the_same_seed_plays_the_same_game() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();

    let first = play(config.path(), sessions.path(), "first", "42", &GAME);
    let second = play(config.path(), sessions.path(), "second", "42", &GAME);
    let other = play(config.path(), sessions.path(), "other", "43", &GAME);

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
    let restarted = play(config.path(), sessions.path(), "restarted", "7", &GAME);

    // The same commands in a single run, fed to the prompt.
    let mut shell = binary(config.path(), sessions.path())
        .args(["--session", "single", "--seed", "7"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let typed: String = GAME.iter().map(|command| format!("{command}\n")).collect();
    std::io::Write::write_all(&mut shell.stdin.take().unwrap(), typed.as_bytes()).unwrap();
    let output = shell.wait_with_output().unwrap();
    let transcript = String::from_utf8_lossy(&output.stdout);
    assert!(
        transcript.contains(r#"session "single", seed 7"#),
        "{transcript}"
    );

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
fn a_session_started_without_a_seed_says_the_seed_that_plays_it_again() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();

    let unseeded: Vec<_> = GAME
        .iter()
        .map(|command| game(config.path(), sessions.path(), command))
        .collect();
    let seed = game(config.path(), sessions.path(), "seed");
    let replayed = play(config.path(), sessions.path(), "again", seed.trim(), &GAME);

    assert_eq!(replayed, unseeded);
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

// Runs each of `commands` as a one-shot command in session `game`, the first
// seeded with 42.
fn play_game(config: &Path, sessions: &Path, commands: &[&str]) {
    play(config, sessions, "game", "42", commands);
}

fn history(config: &Path, sessions: &Path) -> String {
    game(config, sessions, "history")
}

fn header(sessions: &Path, file: &str) -> serde_json::Value {
    let log = std::fs::read_to_string(sessions.join(file)).unwrap();
    let first = log.lines().next().unwrap();
    serde_json::from_str(first).unwrap()
}

#[test]
fn history_lists_exactly_the_commands_that_changed_the_session() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();

    play_game(
        config.path(),
        sessions.path(),
        &[
            "draw loot",
            "tables",
            "roll 1d10",
            "help",
            "dance",
            "check bends",
            "effects bends",
            "draw   deck  ",
        ],
    );

    assert_eq!(
        history(config.path(), sessions.path()),
        "  1  draw loot\n  2  roll 1d10\n  3  check bends\n  4  draw   deck\n"
    );
}

#[test]
fn history_of_a_new_session_writes_nothing() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();

    assert_eq!(history(config.path(), sessions.path()), "");
    assert!(std::fs::read_dir(sessions.path()).unwrap().next().is_none());
}

#[test]
fn another_program_version_begins_a_new_segment_and_keeps_the_old() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &["draw loot", "roll 1d10"]);
    let path = sessions.path().join("game.log");
    let log = std::fs::read_to_string(&path).unwrap();
    let version = format!(r#""program":"{}""#, env!("CARGO_PKG_VERSION"));
    std::fs::write(&path, log.replace(&version, r#""program":"0.0.0""#)).unwrap();

    game(config.path(), sessions.path(), "draw deck");

    let old = header(sessions.path(), "game.1.log");
    assert_eq!(old["program"], "0.0.0");
    let new = header(sessions.path(), "game.log");
    assert_eq!(new["segment"], 2);
    assert_eq!(new["reason"], "version");
    assert_eq!(history(config.path(), sessions.path()), "  1  draw deck\n");
}

#[test]
fn an_edited_config_file_begins_a_new_segment_and_keeps_the_old() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &["draw loot"]);
    let deck = config.path().join("tables/deck.toml");
    let edited = std::fs::read_to_string(&deck).unwrap() + "\n# edited\n";
    std::fs::write(&deck, edited).unwrap();

    game(config.path(), sessions.path(), "roll 1d6");

    assert!(sessions.path().join("game.1.log").exists());
    assert_eq!(header(sessions.path(), "game.log")["reason"], "config");
}

#[test]
fn a_session_saved_before_the_log_starts_one() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    std::fs::write(
        sessions.path().join("game.json"),
        r#"{"version": 2, "config_hashes": {}, "bags": {}, "tables": {}}"#,
    )
    .unwrap();

    let output = launch(config.path(), sessions.path(), &in_game("draw loot"));

    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let header = header(sessions.path(), "game.log");
    assert_eq!(header["segment"], 1);
    assert_eq!(header["reason"], "new");
    assert_eq!(history(config.path(), sessions.path()), "  1  draw loot\n");
}

#[test]
fn a_cut_off_last_line_is_dropped_with_a_note_on_stderr_only() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &["draw loot"]);
    let path = sessions.path().join("game.log");
    let log = std::fs::read_to_string(&path).unwrap() + r#"{"offset":2,"comm"#;
    std::fs::write(&path, log).unwrap();

    let output = launch(config.path(), sessions.path(), &in_game("history"));

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("game.log: the last line was cut off"),
        "{stderr}"
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "  1  draw loot\n");

    // And the next change writes the log whole, rather than after the half
    // line.
    game(config.path(), sessions.path(), "roll 1d6");
    let output = launch(config.path(), sessions.path(), &in_game("history"));
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "  1  draw loot\n  2  roll 1d6\n"
    );
}

#[test]
fn a_log_that_cannot_be_used_begins_a_new_segment_with_a_note_on_stderr() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &["draw loot"]);
    std::fs::remove_file(sessions.path().join("game.log")).unwrap();

    let output = launch(config.path(), sessions.path(), &in_game("roll 1d6"));

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr
            .contains("the session's log couldn't be used (it is missing), a new one starts here"),
        "{stderr}"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.starts_with("1d6 = "), "{stdout}");
    assert_eq!(header(sessions.path(), "game.log")["reason"], "recovery");
}

// The arguments for the given `command`, typed in the session "game".
fn in_game(command: &str) -> Vec<&str> {
    let mut args = vec!["--session", "game"];
    args.extend(command.split(' '));
    args
}

fn game(config: &Path, sessions: &Path, command: &str) -> String {
    run(config, sessions, &in_game(command))
}

const REWOUND: [&str; 5] = [
    "draw loot",
    "draw deck",
    "roll 3d6",
    "draw loot 2",
    "draw deck 2",
];

#[test]
fn after_a_rewind_the_same_commands_print_the_same_again() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &["roll 1d6"]);
    let first: Vec<_> = REWOUND
        .iter()
        .map(|command| game(config.path(), sessions.path(), command))
        .collect();

    let rewound = game(config.path(), sessions.path(), "rewind 3");
    let again: Vec<_> = REWOUND[2..]
        .iter()
        .map(|command| game(config.path(), sessions.path(), command))
        .collect();

    assert_eq!(rewound, "rewound to 3 (draw deck)\n");
    assert_eq!(again, first[2..]);
    // The segment before the rewind is kept whole.
    let archived = std::fs::read_to_string(sessions.path().join("game.1.log")).unwrap();
    assert_eq!(archived.lines().count(), 7, "{archived}");
    assert_eq!(header(sessions.path(), "game.log")["reason"], "rewind");
}

#[test]
fn a_rewind_that_cannot_be_done_changes_nothing_and_says_why() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &REWOUND[..4]);
    let saved = std::fs::read(sessions.path().join("game.json")).unwrap();

    let past_the_end = game(config.path(), sessions.path(), "rewind 9");

    assert_eq!(past_the_end, "cannot rewind to 9: the log ends at 4\n");
    assert_eq!(
        std::fs::read(sessions.path().join("game.json")).unwrap(),
        saved
    );

    // A fingerprint changed by hand: replay can't match it.
    let path = sessions.path().join("game.log");
    let log = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<_> = log.lines().map(str::to_string).collect();
    let mut entry: serde_json::Value = serde_json::from_str(&lines[2]).unwrap();
    entry["state"] = "0000000000000000".into();
    lines[2] = entry.to_string();
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();

    let tampered = game(config.path(), sessions.path(), "rewind 3");

    assert_eq!(
        tampered,
        "cannot rewind: replay differs from the log at 2 (draw deck)\n"
    );
    assert_eq!(
        std::fs::read(sessions.path().join("game.json")).unwrap(),
        saved
    );
    assert!(!sessions.path().join("game.1.log").exists());
}

#[test]
fn commands_the_last_save_missed_are_replayed_with_a_note() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &REWOUND[..2]);
    let file = sessions.path().join("game.json");
    let before = std::fs::read(&file).unwrap();
    game(config.path(), sessions.path(), REWOUND[2]);
    game(config.path(), sessions.path(), REWOUND[3]);
    let tables = game(config.path(), sessions.path(), "tables");

    // As if the program stopped twice between writing the log and saving.
    std::fs::write(&file, before).unwrap();
    let output = launch(config.path(), sessions.path(), &in_game("tables"));

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr, "replayed 2 commands the last save missed\n");
    assert_eq!(String::from_utf8_lossy(&output.stdout), tables);
    let next = game(config.path(), sessions.path(), REWOUND[4]);
    let history = history(config.path(), sessions.path());
    assert_eq!(history.lines().count(), 5, "{history}");
    assert!(!next.is_empty());
}

#[test]
fn a_log_with_no_session_file_opens_the_session_as_it_left_it() {
    let config = setup();
    let played = tempfile::tempdir().unwrap();
    play_game(config.path(), played.path(), &REWOUND);
    let tables = game(config.path(), played.path(), "tables");

    // Only the log, in an empty sessions directory, as a bug report arrives.
    let reported = tempfile::tempdir().unwrap();
    std::fs::copy(
        played.path().join("game.log"),
        reported.path().join("game.log"),
    )
    .unwrap();
    let next = game(config.path(), played.path(), "draw deck");

    let output = launch(config.path(), reported.path(), &in_game("tables"));

    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), tables);
    assert_eq!(game(config.path(), reported.path(), "draw deck"), next);
}

#[test]
fn rewinding_a_segment_copied_back_in_never_overwrites_an_archive() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &REWOUND[..2]);
    game(config.path(), sessions.path(), "rewind 1");
    game(config.path(), sessions.path(), "rewind 0");
    let archived = |segment| {
        let path = sessions.path().join(format!("game.{segment}.log"));
        std::fs::read_to_string(path).unwrap()
    };
    let second = archived(2);

    // Segment 1 back as the log, beside archives 1 and 2.
    std::fs::write(sessions.path().join("game.log"), archived(1)).unwrap();
    std::fs::remove_file(sessions.path().join("game.json")).unwrap();
    game(config.path(), sessions.path(), "rewind 0");
    game(config.path(), sessions.path(), "rewind 0");

    assert_eq!(archived(2), second);
    assert!(
        header(sessions.path(), "game.log")["segment"]
            .as_u64()
            .unwrap()
            > 3
    );
}

#[test]
fn a_checkpoint_from_before_a_new_program_version_can_be_gone_back_to() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &GAME[..3]);
    let made = game(config.path(), sessions.path(), "checkpoint end of night 1");
    let tables = game(config.path(), sessions.path(), "tables");
    let next = game(config.path(), sessions.path(), GAME[3]);

    // As if another version of the program had written the log.
    let path = sessions.path().join("game.log");
    let log = std::fs::read_to_string(&path).unwrap();
    let version = format!(r#""program":"{}""#, env!("CARGO_PKG_VERSION"));
    std::fs::write(&path, log.replace(&version, r#""program":"0.0.0""#)).unwrap();
    // That log is only archived with the first change, but its checkpoint
    // can be reached before then.
    let listed = game(config.path(), sessions.path(), "checkpoints");
    game(config.path(), sessions.path(), "roll 1d6");
    let rewound = game(config.path(), sessions.path(), "rewind end of night 1");

    assert_eq!(made, "checkpoint \"end of night 1\" at 4\n");
    assert!(listed.starts_with("  end of night 1  "), "{listed}");
    assert_eq!(rewound, "rewound to \"end of night 1\"\n");
    assert_eq!(game(config.path(), sessions.path(), "tables"), tables);
    assert_eq!(game(config.path(), sessions.path(), GAME[3]), next);
}

#[test]
fn a_checkpoint_rewound_past_can_be_gone_forward_to() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &GAME[..1]);
    game(config.path(), sessions.path(), "checkpoint the start");
    for command in &GAME[1..3] {
        game(config.path(), sessions.path(), command);
    }
    game(config.path(), sessions.path(), "checkpoint end of night 1");
    let tables = game(config.path(), sessions.path(), "tables");

    game(config.path(), sessions.path(), "rewind 1");
    let back = history(config.path(), sessions.path());
    game(config.path(), sessions.path(), "rewind end of night 1");

    assert_eq!(back, "  1  draw loot 3\n");
    assert_eq!(game(config.path(), sessions.path(), "tables"), tables);
    let listed = game(config.path(), sessions.path(), "checkpoints");
    let names: Vec<_> = listed
        .lines()
        .map(|line| line.split("  ").nth(1).unwrap())
        .collect();
    assert_eq!(names, ["the start", "end of night 1"], "{listed}");
}

#[test]
fn a_one_shot_checkpoint_prints_only_its_answer() {
    let config = setup();
    let sessions = tempfile::tempdir().unwrap();
    play_game(config.path(), sessions.path(), &GAME[..1]);

    let output = launch(
        config.path(),
        sessions.path(),
        &in_game("checkpoint end of night 1"),
    );

    assert!(output.status.success());
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "checkpoint \"end of night 1\" at 2\n"
    );
}
