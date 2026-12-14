# Seeded sessions and a command log

Functional spec. Status: implemented, 2026-12-14. The decisions behind it are in
[ADR 0001](../adr/0001-seeded-sessions-with-a-command-log.md). Extended by
[checkpoints](checkpoints.md), which changes the log's entry lines.

## Problem

Every random choice comes from `rand::rng()`, seeded by the operating system
and never recorded. That covers a marble from a bag, a row from a table, every
die in an encounter's text, `roll`, and ratchet checks. So:

- A strange state someone reports can't be reproduced: following their steps
  gives different draws.
- Tests can check statistics, never an exact sequence.
- Nothing records what happened in a session, so it can't be stepped back.

## Goals

- The same seed, config and program version give the same results for the
  same commands.
- Every command that changes a session is recorded, in order, with an offset.
- A session can be rebuilt as it was after any recorded offset, and carried on
  from there.
- A session sent in a bug report can be opened and stepped through.

## Non-goals

- Replaying a log written by another program version, or against edited config
  files. Each of those starts a new log.
- An `undo` command. `rewind` comes close; a proper one can follow.
- Two shells on one session at once. As today, the last save wins.

## Behaviour

### Seeds

- Every session has a seed, a whole number up to 2^64 − 1. A new session takes
  a random one from the operating system unless `--seed` gives it. The player
  can always see it: the shell shows it when it starts
  (`…, session "derelict", seed 8812…`), and `seed` prints it, so any game can
  be started again from the beginning.
- `--seed N` (`N` up to 2^64 − 1) starts a new session from seed `N`. Like
  `--session`, it goes before the command:
  `ttrpg-engine --session repro --seed 42 draw encounters`.
- `--seed` for a session that already exists is refused with exit status 2:
  `cannot seed session "derelict": it already exists, pick a new --session name`.
  Reseeding would make its log impossible to replay.
- The generator's state is saved with the session, along with its seed. Quitting and starting again
  carries on with the same next numbers: restarting is not a reroll.
- `reset` puts bags and tables back as their files have them. The generator
  carries on; resetting it too would replay the same draws.

### What counts as a change

Rolling dice now changes the session, because the generator has moved on.
Besides today's changes (`draw`, `push`, `pull`, `refill`, `reset`, a `check`
that hits), these now save and are recorded:

- a `check` that rolls safe
- `roll`
- `render` of text with dice in it
- a command that fails after it has rolled

Commands that roll nothing still don't: `tables`, `effects`, `help`, `history`,
an unknown command, a command that fails before rolling.

### The log

- Each command that changed the session is appended to the session's log
  *before* the session file is saved (write-ahead), with its offset: 1, 2, 3, …
  in the current segment.
- The command is recorded as typed, trimmed: `draw enc 3`. Name resolution is
  deterministic for the same config, so the typed form replays exactly.
- Each command also records a fingerprint of the session after it. Replay
  compares them and stops at the first difference.
- One-shot commands are recorded the same way as commands at the prompt.

### `history`

Lists the current segment's commands with their offsets:

```text
> history
  1  draw encounters 3
  2  push */bends
  3  roll 1d10
  4  check alice/bends
```

### `rewind N`

- Rebuilds the session as it was right after offset `N`, by replaying the
  segment from its start, then carries on from there. `rewind 0` goes back to
  the segment's start. It prints `rewound to 2 (push */bends)`.
- Nothing is lost: the segment is archived as it was, and a new segment starts
  with the same start state and commands 1 to `N`. Offsets carry on from `N + 1`.
- `rewind` itself isn't recorded: it moves through the history rather than
  adding to it.
- If replay doesn't match the record, nothing changes and the error names the
  offset: `cannot rewind: replay differs from the log at 3 (roll 1d10)`.
- An offset past the end changes nothing: `cannot rewind to 9: the log ends at 4`.

### Segments

A segment is one log: the session it starts from, then commands. A new segment
starts, and the old one is archived, when:

- the session is new, or its file predates the log (format 2)
- the program version differs from the one that wrote the current segment
- a config file the session uses was edited. The existing restore rules decide
  what the session looks like; the new segment starts from that.
- the log can't be used on start (below)
- a `rewind`

### On start

The session file is a snapshot. It records which segment and offset it
reflects.

| On start | What happens |
|---|---|
| The session file and log agree | As today. |
| The log has commands past the snapshot (a crash between writing the log and saving) | They're replayed. Note: `replayed 1 command the last save missed`. |
| The log's last line is cut off (a crash mid-write) | It's dropped, with a note. |
| The log is behind the snapshot, missing, unreadable or from another segment | A new segment starts from the snapshot. Note: `the session's log couldn't be used (…), a new one starts here`. The session itself is fine. |
| A log and no session file | The session is rebuilt by replaying the log. This is how a bug report is opened. |
| A format 2 session file | It loads with a fresh random seed, and a first segment starts. No note. |

If appending to the log fails while running, the program says so and carries
on, as with a failed save today (`cannot record the command: …`). The session
file is still saved; the next start finds the log behind and starts a new
segment.

### Bug reports

Send `<name>.json`, `<name>.log` and any config files you changed. To look into
it, put them in an empty sessions directory (`MOTHERSHIP_SESSIONS`) with the
same config and program version, then use `history` and `rewind`. To replay an
archived segment instead, copy it in as `<name>.log` without the session file.

## Files

Beside `<name>.json` in the sessions directory:

- `<name>.log` is the current segment.
- `<name>.<n>.log` is archived segment `n`. Session names can't contain dots,
  so these never clash with a session.

The session file moves to format 3, gaining the generator and its place in the
log:

```json
{
  "version": 3,
  "generator": { "seed": 42, "rng": { "s": [1, 2, 3, 4] } },
  "log": { "segment": 3, "offset": 4 },
  "config_hashes": { "…": "…" },
  "bags": { "…": "…" }
}
```

A log is JSON Lines. The first line is the segment's header, then one line per
command:

```json
{"segment":3,"program":"0.1.0","reason":"version","start":{"version":3,"generator":{"seed":42,"rng":{"s":[1,2,3,4]}},"…":"…"}}
{"offset":1,"command":"draw encounters 3","state":"9f3c2a1be0d4471c"}
{"offset":2,"command":"push */bends","state":"0b7e55d01c93a2f4"}
```

- `start` is the whole session as the segment began, generator included, so a
  segment can be replayed on its own.
- `reason` is why the segment began: `new`, `version`, `config`, `recovery` or
  `rewind`.
- `state` is the fingerprint of the session file the command produced, using
  the FNV-1a fingerprint the config files already use.

## Determinism requirements

For the same seed, config and program version to give the same results:

1. Every random choice takes its numbers from the session's generator: bag and
   table draws, and dice anywhere (encounter text, `roll`, `render`, ratchet
   checks). Nothing calls `rand::rng()` except to pick a new session's seed.
2. A bag keeps its marbles in a fixed order. Today the order comes from
   iterating a `HashMap`, which Rust randomises on every run, so the same seed
   could pick a different marble. A table's rows are in a `HashMap` too, but a
   roll finds the one row containing it, so their order doesn't matter.
3. Commands read nothing that varies beyond the config files the fingerprints
   cover: no clock and no environment.

## Changes by area

| Area | Change |
|---|---|
| `Cargo.toml` | rand's `serde` feature, to save the generator. No new crate. |
| `draw.rs`, `bags/`, `tables/` | `draw` takes the generator. A bag keeps a fixed marble order. |
| `encounters/dice.rs`, `markup/` | Dice take the generator. |
| `ratchets/` | `check` takes the generator. |
| `persistence/session.rs` | Format 3: the generator, segment and offset. |
| `persistence/log.rs` (new) | Segments: append, read, archive, recover. Its own `LogError`. |
| `shell.rs` | Owns the generator. Records commands. `history` and `rewind`. Dice rolls count as changes. |
| `main.rs` | `--seed`. Recovery and new segments on start. Writes the log, then the session file. |
| Docs | `docs/sessions.md`, README, `help`, TODO. |

## Acceptance criteria

Each can be checked by running the binary against temporary directories:

1. Two new sessions started with `--seed 42` print the same output for the same
   commands.
2. `--seed` for an existing session exits with status 2 and a message naming
   it, and leaves the session unchanged.
3. A seeded session that quits after some commands and starts again prints the
   same output for the rest as a run that never quit.
4. `history` lists exactly the commands that changed the session, from offset
   1. `roll 1d10` and a safe `check` are listed. `tables`, `help` and unknown
   commands aren't.
5. After `rewind N`, typing the commands that came after `N` again prints the
   same output as the first time.
6. `rewind` past the end, or through a log whose fingerprints don't match,
   changes nothing and says why, naming the offset.
7. A log whose header names another program version, or a session whose config
   file was edited, starts a new segment on start. The old one is kept as
   `<name>.<n>.log`.
8. A command in the log past the session file's offset is replayed on start,
   with a note on stderr. A cut-off last line is dropped, with a note.
9. A sessions directory holding only `<name>.log` opens the session as the log
   left it.
10. A format 2 session file loads and starts a log.
11. One-shot commands still print only their answer on stdout. Every note above
    goes to stderr.
12. A session started without `--seed` prints its seed for `seed`, and a new
    session started with `--seed` and that number prints the same output for
    the same commands.

## Decided questions

These were open when the spec was agreed; each went with its proposal.

1. **What counts as a version change?** The crate version (`0.1.0` today). It
   rarely changes during development, so a build that draws differently under
   the same version is only caught by the fingerprint check, at the next
   replay. The alternative was a constant bumped by hand whenever drawing
   changes, as `SessionFile::VERSION` is for the file format.
2. **Should `rewind` print each replayed command's output?** No, it's silent:
   `history`, `tables` and `effects` show where it ended up. Printing would
   help when looking into a report, but it's noisy otherwise.
3. **Should archived segments ever be cleaned up?** Not for now: they're small
   (a session file and a line per command) and kept forever. A `prune` command
   could come later.

Found in review, after the spec was agreed:

4. **How does a player learn a session's seed?** At first they couldn't: only
   the generator's state was saved, and a session started without `--seed` had
   no seed at all. Now the generator is always built from a seed and keeps it,
   so the seed is saved and replayed with it, and the shell and `seed` show it.

## Slices

Each is one change, with tests, that leaves the gate green.

- [ ] 1. **Generator plumbing.** `draw`, dice and checks take `&mut impl Rng`,
  and bags keep a fixed order. Players see no difference. Checkpoint: seeded
  unit tests assert exact sequences, and the statistical tests still pass.
- [ ] 2. **The seed in the session.** Format 3 saves the generator, with
  migration from format 2. `--seed`. Dice rolls count as changes.
  Checkpoint: criteria 1, 2, 3 and 10.
- [ ] 3. **The log.** Write-ahead appends, `history`, and new segments for new
  sessions, version changes, edited config and an unusable log.
  Checkpoint: criteria 4, 7 and 11.
- [ ] 4. **Replay.** Recovering a missed tail or a cut-off line, opening from a
  log alone, and `rewind` with the fingerprint check. Checkpoint: criteria 5,
  6, 8 and 9.
- [ ] 5. **Docs.** `docs/sessions.md` (the log, bug reports), README, `help`,
  and the TODO item ticked.
