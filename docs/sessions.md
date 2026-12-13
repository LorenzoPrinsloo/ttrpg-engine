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

## When it saves

After every command that changes something (`draw`, `push`, `pull`, `refill`, `reset`, and a `check` that hits), the session is saved straight away. Quitting any way at all, even closing the terminal, loses nothing. Commands that only look (`tables`, `effects`, `roll`, `render`, `help`) don't save, and neither does a `check` that rolls safe.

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

Each session is one file, `<name>.json`, in:

| | |
|---|---|
| `MOTHERSHIP_SESSIONS` | if set, this directory |
| macOS | `~/Library/Application Support/ttrpg-engine/sessions` |
| Linux | `~/.local/share/ttrpg-engine/sessions` (or `$XDG_DATA_HOME`) |
| Windows | `%APPDATA%\ttrpg-engine\sessions` |

Sessions are kept apart from the config, so drawing doesn't keep changing files you might have in version control. To back up a campaign, or branch it before a risky choice, copy the file. To delete a session, delete the file.

## What's in a session file

A session file has the same shape as the TOML files, as JSON, plus a fingerprint of each config file:

```json
{
  "version": 2,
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
/path/to/sessions/future.json: saved by a newer version (format 3, this one reads up to 2)
```

The version check matters: a file from a newer build might hold fields this build doesn't know about, and saving over it would quietly erase them. Fix or move the file, or use a different session name.
