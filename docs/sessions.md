# Sessions

A session is one game's saved state: what's left in every bag, which rows of each unique table have come up, and where every [ratchet](ratchets.md) stands, including each [player's](players.md) own copies. Sessions mean a bag that has given out three encounters still has seven left next week, a unique artifact found in one game stays found, and Alice's Bends is still at 23 when she comes back to THE DEEP.

## Picking a session

```sh
ttrpg-engine --session derelict          # interactive, in the "derelict" session
ttrpg-engine --session=derelict draw art # one-shot, same session
ttrpg-engine draw art                    # no flag: the session called "default"
```

`--session` has to come before the command, so text inside a command is never mistaken for it. Names can use letters, digits, `-` and `_`. Anything else, such as `../elsewhere`, is refused:

```text
"../x" is not a session name, use letters, digits, `-` and `_`
```

### Seeds

Every random choice a session makes, which marble, which row, every die, comes from one generator that is saved with the session. The generator starts from a seed, a whole number, and the same seed and commands always give the same game. A new session takes a random seed from the operating system, so each game draws differently, or `--seed` gives one of your own:

```sh
ttrpg-engine --session repro --seed 42 draw encounters 3
```

Every session keeps its seed. The shell shows it when it starts, and `seed` prints it, so any game can be played again from the beginning:

```text
$ ttrpg-engine --session derelict seed
8812739104659270013
$ ttrpg-engine --session derelict-again --seed 8812739104659270013 draw encounters 3
```

A seed only starts a session. For one that already exists, `--seed` is refused with status 2, and the session is left as it was:

```text
cannot seed session "derelict": it already exists, pick a new --session name
```

## When it saves

After every command that changes something, the session is saved straight away: `draw`, `push`, `pull`, `refill`, `reset`, and anything that rolls dice, which is `check`, `roll`, and `render` with dice in it. A roll changes the session even when nothing else does, because the generator has moved on, and the next roll has to carry on from there. Quitting any way at all, even closing the terminal, loses nothing. Commands that only look (`tables`, `effects`, `history`, `seed`, `help`) don't save.

```text
$ ttrpg-engine --session derelict draw encounters 3
encounters: 3 Escaped Child Android(s)
encounters: 5 Security Android(s) (pg. 10)
encounters: 4 Former CLOUDBANK Research Scientist(s)
$ ttrpg-engine --session derelict tables
Bags
  artifacts    100 left  unique
  encounters     7 left
Tables
  rumours        5 rows
```

A save writes to a temporary file in the same directory, flushes it to disk, then renames it over the old one. The rename is atomic, so a crash part-way through leaves the previous save intact, never half a file. If a save fails, for example because the disk is full, the program reports it and carries on, and the next change tries again.

## The log

Each command that changes a session is also written to the session's log, before the session is saved:

```text
$ ttrpg-engine --session derelict history
  1  draw encounters 3
  2  push alice/bends 1d10
  3  roll 1d10
  4  check alice/bends
```

A command is kept as typed, with a fingerprint of the session it left. Replaying the log from its start, with the same program version and config files, gives the same session, so a log is a record of the game that can be gone back through.

### Rewinding

`rewind N` takes the session back to just after command `N`, by replaying the log from its start. `rewind 0` goes back to the start of the log.

```text
$ ttrpg-engine --session derelict rewind 2
rewound to 2 (push alice/bends 1d10)
$ ttrpg-engine --session derelict history
  1  draw encounters 3
  2  push alice/bends 1d10
```

Nothing is lost: the log is kept as it was, and a new one carries on with commands 1 to `N`, so the next command is 3. Typing the same commands again gives the same results as the first time. A rewind that can't be done changes nothing and says why:

```text
cannot rewind to 9: the log ends at 4
cannot rewind: replay differs from the log at 3 (roll 1d10)
```

The second means the session no longer replays as it was played: the log was edited by hand, or the program has a bug worth reporting.

### Checkpoints

`checkpoint <name>` names the session as it stands, such as the end of a game night, so you can come back to it by that name later. The name is exactly what you typed:

```text
$ ttrpg-engine --session derelict checkpoint end of night 1
checkpoint "end of night 1" at 14
```

`checkpoints` lists them all, oldest first, with when each was made. One in the current log also shows its number in `history`, where it appears as `── end of night 1`:

```text
$ ttrpg-engine --session derelict checkpoints
  before the derelict  7 Dec 2026, 22:41
  end of night 1       14 Dec 2026, 23:10  at 14
```

`rewind end of night 1` goes back to it from anywhere: after more commands, after other rewinds, even after a program update or an edited table, which `rewind N` can't cross. A checkpoint keeps a whole copy of the session, so nothing is replayed. A config file edited since then starts as the file has it, with a note. The log starts again at the checkpoint, and the one it replaces is kept, so a checkpoint you rewound past is still there to go forward to.

A name can't be empty, a whole number (`rewind 3` means command 3), or one the session has used already.

### Segments

A log starts afresh, and the old one is kept beside it, when:

- the session is new, or was saved before sessions kept a log
- the program is a different version from the one that wrote the log, which may roll dice differently
- a config file changed since the log began
- the log can't be carried on, as below
- a `rewind`

Each log is a segment, numbered from 1. The current one is `<name>.log`; older ones are `<name>.<segment>.log`. They're small, and kept until you delete them.

### On start

The session file is a snapshot, and it records how far through the log it is. When they don't agree, the log is put right:

| On start | What happens |
|---|---|
| The log has commands the session file missed, because the program stopped between writing the log and saving | They're replayed. Note: `replayed 1 command the last save missed` |
| The log's last line is cut off, by a crash while it was written | It's dropped, with a note |
| The log is missing, can't be read, is behind the session file, from another segment, or doesn't replay | A new log starts from the session file, which is fine. Note: `the session's log couldn't be used (it is missing), a new one starts here` |
| There's a log and no session file | The session is rebuilt by replaying the log |

A session that is only looked at writes nothing: a new log is written with the first change.

### Bug reports

To report something strange, send `<name>.json`, `<name>.log` and any config files you changed. To look into one, put the log in an empty sessions directory (`MOTHERSHIP_SESSIONS`), and run the same program version with the same config. The session opens as the log left it; `history` and `rewind` go through it. To replay an archived segment instead, copy it in as `<name>.log`.

A log on its own has to replay exactly, or the program stops rather than start a different game:

```text
/path/to/sessions/repro.log: written by version 0.2.0, this is 0.1.0: open it with that version
/path/to/sessions/repro.log: written with other config files than these: open it with the ones it was written with
/path/to/sessions/repro.log: cannot open the session from its log: replay differs from the log at 3 (roll 1d10)
```

## Putting things back

| Command | Bags | Tables | Ratchets |
|---|---|---|---|
| `refill [name]` | Back to full: every marble, in the file's ratios | Every row back in play, if the table is unique. Otherwise there's nothing to put back | Back to its floor, with no hits recorded |
| `reset [name]` | Exactly as the file has it, including any `remaining` counts the file sets | Exactly as the file has it, including rows the file marks `used` | Exactly as its files have it: the ratchet's own, and the player's for a player's copy |

Without a name, `reset` applies to everything, ratchets and players included. A bare `refill` puts back every bag and table, but leaves ratchets where the game has put them: The Bends doesn't heal because a bag was refilled.

```text
$ ttrpg-engine --session derelict refill encounters
encounters refilled, 10 available
$ ttrpg-engine --session derelict refill rumours
rumours rolls fresh every time, nothing to put back
$ ttrpg-engine --session derelict reset
everything is back to how its file has it
```

A file can start a bag part-drawn, or a table with rows already used. That's useful for a scenario that begins mid-expedition:

```toml
[[items]]
ratio = 0.3
text = '''[1d10] Escaped Child Android(s)'''
remaining = 1   # only one of the three left

[[rows]]
range = "10"
text = '''{bright cyan|**Something answers.**}'''
used = true     # already happened
```

`remaining` counts marbles after the ratios are reduced, so `0.3` in a bag of ten has at most 3. An entry without `remaining` starts full.

## Where sessions are kept

Each session is a file, `<name>.json`, and its logs, `<name>.log` and `<name>.<segment>.log`, in:

| | |
|---|---|
| `MOTHERSHIP_SESSIONS` | if set, this directory |
| macOS | `~/Library/Application Support/ttrpg-engine/sessions` |
| Linux | `~/.local/share/ttrpg-engine/sessions` (or `$XDG_DATA_HOME`) |
| Windows | `%APPDATA%\ttrpg-engine\sessions` |

Sessions are kept apart from the config, so drawing doesn't keep changing files you might have in version control. To back up a campaign, or branch it before a risky choice, copy its files under the new name. To delete a session, delete its files: a log left on its own opens the session again.

## What's in a session file

A session file has the same shape as the TOML files, as JSON, plus the generator and its seed, how far through the log it is, and a fingerprint of each config file:

```json
{
  "version": 3,
  "generator": { "seed": 42, "rng": { "s": [10480902020225809365, 444675446249520128, 10583861007572998461, 12153875327870212966] } },
  "log": { "segment": 2, "offset": 2 },
  "config_hashes": {
    "bags/artifacts.toml": "c6c5ae1bcad5b1bb",
    "bags/encounters.toml": "c06146d1aa9ca249",
    "players/alice.toml": "5c0277d739bd0253",
    "ratchets/bends.toml": "b8cd27997cdde0a2",
    "tables/rumours.toml": "26777e5e94da3bc5"
  },
  "bags": {
    "encounters": {
      "unique": false,
      "items": [
        { "ratio": 0.1, "text": "A Diver", "remaining": 1 },
        { "ratio": 0.1, "text": "Ghost in the Machine", "remaining": 0 }
      ]
    }
  },
  "tables": {
    "rumours": {
      "unique": false,
      "rows": [
        { "range": "1-3", "text": "The **reactor** shudders. Everyone Close takes {red|[1d5] Stress}.", "used": false }
      ]
    }
  }
}
```

(Shortened: a real file lists every item and row.)

A ratchet is saved with its level and the hits its check has recorded. Hits are keyed by the first number of the row's range, so `"0": 2` means the `00-09` row has come up twice. Shared ratchets go under `ratchets`, and each player's copies under `players`:

```json
{
  "ratchets": {},
  "players": {
    "alice": {
      "ratchets": {
        "bends": {
          "level": 23,
          "floor": 0,
          "hits": { "0": 2, "40": 1 },
          "payoff": {
            "check": {
              "die": "1d100-1",
              "trigger": "at-or-under",
              "rows": [
                { "range": "0-9", "text": "**Increased Empathy.** Gain *1 Stress* every time you see/hear an android die.", "uses": 1 }
              ]
            }
          }
        }
      }
    }
  }
}
```

Players are the one exception to "the same shape as the TOML files". A player file only names its ratchets and where they start, while the session keeps each whole copy.

A log is [JSON Lines](https://jsonlines.org/). The first line says which segment it is, the program version that wrote it, why it began, and the whole session as it began. Then there's a line for each command and each checkpoint:

```json
{"segment":2,"program":"0.1.0","reason":"rewind","start":{"version":3,"generator":{"seed":42,"rng":{"s":[…]}},"…":"…"}}
{"kind":"command","offset":1,"line":"draw encounters 3","state":"9f3c2a1be0d4471c"}
{"kind":"command","offset":2,"line":"push alice/bends 1d10","state":"0b7e55d01c93a2f4"}
{"kind":"checkpoint","offset":3,"name":"end of night 1","made":"2026-12-14T23:10:00Z","session":{"version":3,"…":"…"}}
```

A session file in format 2, from before sessions kept a generator and a log, still loads. It gets a fresh generator with a random seed, and its first log starts.

## Editing config files between sessions

When a session loads, every bag and table is checked against the file it came from, using a fingerprint of the file's exact bytes (64-bit FNV-1a). The fingerprint is a stable hash, so a Rust upgrade can't make every save look out of date.

| If the file… | the bag, table or ratchet… |
|---|---|
| hasn't changed | carries on from the session |
| was edited (even a comment) | starts as the file now has it, with a note |
| was deleted | is dropped from the session, with a note |
| is new | starts as the file has it |

A player's copy of a ratchet depends on two files, the player's and the ratchet's, and carries on only if neither has changed. Adding the first player file that names a ratchet turns that ratchet from shared to per-player, so the shared copy in an older save is dropped.

A saved bag can't safely be laid over an edited file, because the file may have new entries or different ratios. So an edited bag starts full and tells you:

```text
bags/encounters.toml changed since the last save, encounters starts full
tables/rumours.toml is gone, the saved rumours is dropped
players/alice.toml changed since the last save, alice/bends starts as its files have it
ratchets/bends.toml is now kept per player, the saved shared bends is dropped
```

Notes go to stderr, so a one-shot command's stdout is only its answer.

## When a session can't be read

If a session file exists but can't be read, the program stops instead of starting fresh. Carrying on would overwrite the saved game on the first draw.

```text
/path/to/sessions/broken.json: EOF while parsing an object at line 2 column 0
/path/to/sessions/future.json: saved by a newer version (format 4, this one reads up to 3)
```

The version check matters: a file from a newer build might hold fields this build doesn't know about, and saving over it would quietly erase them. Fix or move the file, or use a different session name.

A log is different: the session file is enough to carry on from, so a log that can't be used is kept aside and a new one starts, with a note (see [On start](#on-start)).
