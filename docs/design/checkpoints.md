# Checkpoints

Functional spec. Status: implemented, 2026-12-14. Builds on
[seeded sessions and a command log](seeded-sessions.md).

## Problem

`rewind N` goes back by offset, within the current segment of the log. The
points a group wants to come back to, such as the end of a game night, have no
name, and are often out of reach by the next game: a program update or an
edited table starts a new segment, and replay can't cross into an old one.

## Goals

- A player can name the session as it stands, and go back to it by that name
  later, whatever happened since: more commands, rewinds, a new program
  version, edited config files.
- Listing the checkpoints shows when each was made.

## Non-goals

- Deleting or renaming a checkpoint.
- Checkpoints made without being asked for, as on quitting.

## Behaviour

### Making one

`checkpoint <name>` names the session as it stands:

```text
> checkpoint end of night 1
checkpoint "end of night 1" at 14
```

- It is an entry in the log, numbered like a command, after the last one.
- It changes nothing in the session, but it saves: the session file's place in
  the log moves past it.
- The name is what the player typed, trimmed, and nothing else. `rewind`
  matches it exactly.
- These are refused, saying why, and write nothing:
  - no name;
  - a whole number, which `rewind` would take for an offset;
  - a name any checkpoint of the session already has, in any segment.

### Listing them

`checkpoints` lists every checkpoint of the session, oldest first, with the
date and time it was made, in local time. One in the current segment also
shows its offset, as `history` numbers it:

```text
> checkpoints
  before the derelict  7 Dec 2026, 22:41
  end of night 1       14 Dec 2026, 23:10  at 14
```

With none yet, it says `no checkpoints yet: checkpoint <name> makes one`.

The date is only ever shown here. It is no part of the name, of a fingerprint,
or of replay.

`history` shows a checkpoint at its offset, by name:

```text
   13  roll 2d6
   14  ── end of night 1
```

### Going back to one

`rewind <name>` goes back to the checkpoint named `name`, in any segment:

```text
> rewind end of night 1
rewound to "end of night 1"
```

- A new segment begins from the session the checkpoint holds, laid over the
  config as it is now, as loading a session file does. Nothing is replayed.
- A config file edited since the checkpoint starts as the file has it, with
  the same note loading gives. The note is part of the answer, on stdout.
- `history` starts again at the checkpoint, whichever segment it was in.
- The segment it replaces is archived, so nothing is lost. A checkpoint made
  after this one is still there, to go forward to.
- An unknown name changes nothing: `cannot rewind: no checkpoint "…",
  checkpoints lists them`.

`rewind N` works as before. A checkpoint at or before `N` stays in the new
segment; one after it stays reachable by name.

Every command here works one-shot too, as in
`ttrpg-engine --session derelict checkpoint end of night 1`.

## Files

Every log line after the header says what kind of entry it is. A command's
`command` field becomes `line`:

```json
{"kind":"command","offset":13,"line":"roll 2d6","state":"41aa0c9be2d4471c"}
{"kind":"checkpoint","offset":14,"name":"end of night 1","made":"2026-12-14T23:10:00Z","session":{"version":3,"…":"…"}}
```

- `session` is the whole session file as it stood, without its place in the
  log.
- `made` is UTC, in RFC 3339.
- The log format hasn't been released, so there is no migration.

A checkpoint holds about as much as a session file, around 20 KB with the
shipped config. Checkpoints in archived segments are read when the session
opens, so `rewind <name>` and `checkpoints` reach them. An archive that can't
be read is left out, with a note.

## Determinism

`checkpoint` reads the clock, once, for `made`. That doesn't break the rule
that commands read no clock: replay never runs a checkpoint, it passes over
it, and nothing it reads goes into the session.

## Changes by area

| Area | Change |
|---|---|
| `Cargo.toml` | `jiff` with its `serde` feature, for `made`. |
| `persistence/log.rs` | `Entry` is an enum of `Command` and `Checkpoint`. `Log` keeps the archived checkpoints, makes checkpoints, finds them, and restarts from one. |
| `persistence/store.rs` | Lists and reads archived segments. |
| `persistence/session.rs`, `bags/` | `PartialEq` on the session file, so entries compare. |
| `startup.rs` | Reads the archived checkpoints into the log. |
| `shell.rs` | `checkpoint`, `checkpoints`, `rewind <name>`, and checkpoints in `history` and replay. |

## Acceptance criteria

Each can be checked by running the binary against temporary directories:

1. After `checkpoint end of night 1`, more commands, and
   `rewind end of night 1`, `tables` prints what it printed at the checkpoint,
   and typing the same commands again prints the same output.
2. A checkpoint made before the program version changed can be rewound to.
3. `checkpoints` lists each name exactly as typed, oldest first, with a date.
4. A name that is missing, a whole number, or already used is refused, and
   nothing is written.
5. `history` shows a checkpoint at its offset. After `rewind N` to before it,
   `rewind <name>` goes forward to it.
6. One-shot `checkpoint` prints only its answer on stdout.

## Decided questions

1. **Replay to a checkpoint, or keep a copy?** A copy. Replay can't cross
   segments, and a checkpoint is most useful exactly when a week and a program
   update lie between it and now.
2. **What does `history` show after `rewind <name>`?** It starts again at the
   checkpoint, in every case, so there is one way back rather than one per
   segment.
3. **Dates?** With `jiff`, for display only, in local time. The name is what
   the player typed, never the name plus a date.
4. **Unique names?** Across the whole session, so a checkpoint rewound past is
   still reachable by its name, and copies `rewind N` keeps are the same
   checkpoint.
