// The binary end to end: a draw in one run is still gone in the next, and an
// edit to the table file puts it back.
use std::path::Path;
use std::process::{Command, Output};

const PAIR: &str = "unique = true\n\
    [[items]]\nratio = 0.5\ntext = 'left'\n\
    [[items]]\nratio = 0.5\ntext = 'right'\n";

fn run(config: &Path, sessions: &Path, args: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_ttrpg-engine"))
        .args(args)
        .env("MOTHERSHIP_TABLES", config)
        .env("MOTHERSHIP_SESSIONS", sessions)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn left(config: &Path, sessions: &Path, args: &[&str]) -> String {
    let listing = stdout(&run(config, sessions, args));
    listing
        .lines()
        .find(|line| line.contains("pair"))
        .unwrap()
        .trim()
        .to_string()
}

fn setup() -> (tempfile::TempDir, tempfile::TempDir) {
    let config = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(config.path().join("bags")).unwrap();
    std::fs::write(config.path().join("bags/pair.toml"), PAIR).unwrap();

    (config, tempfile::tempdir().unwrap())
}

#[test]
fn a_draw_survives_a_restart() {
    let (config, sessions) = setup();

    run(config.path(), sessions.path(), &["draw", "pair"]);

    assert!(sessions.path().join("default.json").is_file());
    assert_eq!(
        left(config.path(), sessions.path(), &["tables"]),
        "pair           1 left  unique"
    );
}

#[test]
fn sessions_are_kept_apart_by_name() {
    let (config, sessions) = setup();

    run(
        config.path(),
        sessions.path(),
        &["--session", "derelict", "draw", "pair"],
    );

    assert_eq!(
        left(
            config.path(),
            sessions.path(),
            &["--session", "derelict", "tables"]
        ),
        "pair           1 left  unique"
    );
    assert_eq!(
        left(
            config.path(),
            sessions.path(),
            &["--session", "outpost", "tables"]
        ),
        "pair           2 left  unique"
    );
}

#[test]
fn editing_the_file_starts_it_full_with_a_note() {
    let (config, sessions) = setup();
    run(config.path(), sessions.path(), &["draw", "pair"]);

    std::fs::write(
        config.path().join("bags/pair.toml"),
        PAIR.replace("right", "wrong"),
    )
    .unwrap();
    let output = run(config.path(), sessions.path(), &["tables"]);

    assert!(
        stdout(&output).contains("pair           2 left"),
        "{}",
        stdout(&output)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("bags/pair.toml changed"));
}

#[test]
fn looking_saves_nothing() {
    let (config, sessions) = setup();

    run(config.path(), sessions.path(), &["tables"]);

    assert!(std::fs::read_dir(sessions.path()).unwrap().next().is_none());
}

#[test]
fn a_reset_survives_a_restart() {
    let (config, sessions) = setup();
    run(config.path(), sessions.path(), &["draw", "pair"]);

    run(config.path(), sessions.path(), &["reset"]);

    assert_eq!(
        left(config.path(), sessions.path(), &["tables"]),
        "pair           2 left  unique"
    );
}

// Always rolls 3 and hits at or over its level of 0, onto a row that applies
// once.
const BENDS: &str = "[payoff.check]\n\
    die = '3'\n\
    trigger = 'at-or-over'\n\
    [[payoff.check.rows]]\nrange = '1-10'\ntext = 'gain Paranoid'\nuses = 1\n";

#[test]
fn a_check_survives_a_restart() {
    let (config, sessions) = setup();
    std::fs::create_dir_all(config.path().join("ratchets")).unwrap();
    std::fs::write(config.path().join("ratchets/bends.toml"), BENDS).unwrap();

    let first = stdout(&run(config.path(), sessions.path(), &["check", "bends"]));
    let second = stdout(&run(config.path(), sessions.path(), &["check", "bends"]));

    assert!(first.contains("gain Paranoid"), "{first}");
    assert!(!first.contains("used up"), "{first}");
    assert!(second.contains("already used up"), "{second}");
}

#[test]
fn a_pushed_level_survives_a_restart() {
    let (config, sessions) = setup();
    std::fs::create_dir_all(config.path().join("ratchets")).unwrap();
    std::fs::write(config.path().join("ratchets/bends.toml"), BENDS).unwrap();

    run(config.path(), sessions.path(), &["push", "bends", "7"]);
    run(config.path(), sessions.path(), &["pull", "bends", "2"]);
    let listed = stdout(&run(config.path(), sessions.path(), &["tables"]));

    assert!(listed.contains("level 5"), "{listed}");
}

#[test]
fn each_players_copy_is_kept_apart_across_restarts() {
    let (config, sessions) = setup();
    for dir in ["ratchets", "players"] {
        std::fs::create_dir_all(config.path().join(dir)).unwrap();
    }
    std::fs::write(config.path().join("ratchets/bends.toml"), BENDS).unwrap();
    std::fs::write(
        config.path().join("players/alice.toml"),
        "[ratchets.bends]\n",
    )
    .unwrap();
    std::fs::write(config.path().join("players/bob.toml"), "[ratchets.bends]\n").unwrap();

    run(
        config.path(),
        sessions.path(),
        &["push", "alice/bends", "7"],
    );
    let first = stdout(&run(
        config.path(),
        sessions.path(),
        &["check", "bob/bends"],
    ));
    let second = stdout(&run(
        config.path(),
        sessions.path(),
        &["check", "bob/bends"],
    ));
    let listed = stdout(&run(config.path(), sessions.path(), &["tables"]));

    assert!(first.contains("gain Paranoid"), "{first}");
    assert!(!first.contains("used up"), "{first}");
    assert!(second.contains("already used up"), "{second}");
    let level = |name: &str| {
        let line = listed.lines().find(|line| line.contains(name));
        line.unwrap().split_whitespace().last().unwrap().to_string()
    };
    assert_eq!(level("alice/bends"), "7", "{listed}");
    assert_eq!(level("bob/bends"), "0", "{listed}");
}

#[test]
fn effects_lists_what_a_check_has_done() {
    let (config, sessions) = setup();
    std::fs::create_dir_all(config.path().join("ratchets")).unwrap();
    std::fs::write(config.path().join("ratchets/bends.toml"), BENDS).unwrap();

    for _ in 0..2 {
        run(config.path(), sessions.path(), &["check", "bends"]);
    }
    let listed = stdout(&run(config.path(), sessions.path(), &["effects", "bends"]));

    assert!(listed.contains("1×  gain Paranoid"), "{listed}");
    assert!(listed.contains("came up 2 times, used up"), "{listed}");
}

#[test]
fn a_crew_push_moves_every_players_copy() {
    let (config, sessions) = setup();
    for dir in ["ratchets", "players"] {
        std::fs::create_dir_all(config.path().join(dir)).unwrap();
    }
    std::fs::write(config.path().join("ratchets/bends.toml"), BENDS).unwrap();
    std::fs::write(
        config.path().join("players/alice.toml"),
        "[ratchets.bends]\n",
    )
    .unwrap();
    std::fs::write(config.path().join("players/bob.toml"), "[ratchets.bends]\n").unwrap();

    let pushed = stdout(&run(
        config.path(),
        sessions.path(),
        &["push", "*/bends", "7"],
    ));
    let listed = stdout(&run(config.path(), sessions.path(), &["tables"]));

    assert!(
        pushed.contains("alice/bends: 7 = 7, level 0 → 7"),
        "{pushed}"
    );
    assert!(pushed.contains("bob/bends: 7 = 7, level 0 → 7"), "{pushed}");
    for name in ["alice/bends", "bob/bends"] {
        let line = listed.lines().find(|line| line.contains(name)).unwrap();
        assert!(line.ends_with("level 7"), "{listed}");
    }
}

#[test]
fn a_crew_check_rolls_every_players_copy() {
    let (config, sessions) = setup();
    for dir in ["ratchets", "players"] {
        std::fs::create_dir_all(config.path().join(dir)).unwrap();
    }
    std::fs::write(config.path().join("ratchets/bends.toml"), BENDS).unwrap();
    std::fs::write(
        config.path().join("players/alice.toml"),
        "[ratchets.bends]\n",
    )
    .unwrap();
    std::fs::write(config.path().join("players/bob.toml"), "[ratchets.bends]\n").unwrap();

    let first = stdout(&run(config.path(), sessions.path(), &["check", "*/bends"]));
    let second = stdout(&run(config.path(), sessions.path(), &["check", "*/bends"]));

    for name in ["alice/bends", "bob/bends"] {
        assert!(
            first.contains(&format!("{name}: rolled 3 against 0: gain Paranoid")),
            "{first}"
        );
        assert!(
            second.contains(&format!("{name}: rolled 3 against 0, already used up")),
            "{second}"
        );
    }
}
