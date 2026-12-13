# Ratchets

A ratchet is a score that climbs as the crew is exposed to something, such as The Bends, radiation or a countdown, together with what that score leads to. Unlike a bag or a table, you don't draw from a ratchet. You push its level up or pull it down, then either roll a check against it or read off what's in force.

The shipped config has one, The Bends from *Gradient Descent*, in `config/ratchets/bends.toml`. Each crewmember has their own copy of it, so the examples here name a player, as in `alice/bends`. [Players](players.md) explains how those copies work. A ratchet the whole crew shares is named on its own, as in `check radiation`.

## A ratchet file

Each ratchet is one file in `config/ratchets/`, and the file name is the ratchet's name. The top of the file says where the level starts, and how low it can go:

```toml
level = 5   # where it starts; left out, 0
floor = 5   # the lowest it can go; left out, 0
```

A level that starts below its floor is refused. Below that comes the payoff, which is one of two kinds.

### A check

A check rolls a die against the level. A hit looks the roll up in the rows, like a table. This is the start of The Bends:

```toml
[payoff.check]
die = "1d100-1"           # Mothership's d100, read 00-99
trigger = "at-or-under"   # a roll at or under the level hits

[[payoff.check.rows]]
range = "00-09"
text = '''**Increased Empathy.** Gain *1 Stress* every time you see/hear an android die.'''
uses = 1

[[payoff.check.rows]]
range = "10-14"
text = '''**Memory Lapse.** You can't recall certain details about your past. Gain *[1d10] Bends*.'''
```

| Key | |
|---|---|
| `die` | A dice expression, as in markup: `1d10`, `2d6+3`, `1d100-1` |
| `trigger` | `at-or-under` hits when the roll is at or under the level. `at-or-over` hits when it's at or over |
| `range` | The rolls a row covers, written as in a table. The rows have to cover every roll the die can make, or the file is refused |
| `text` | [Markup](markup.md), as in bags and tables. Write it in `'''` quotes |
| `uses` | How many hits apply the row. Left out, every hit does. `uses = 1` is a lasting condition, which a second hit doesn't repeat. `0` is refused |

A row hit after its uses have run out still counts the hit, but nothing happens.

### Thresholds

Threshold steps have no roll. Each step switches on once the level reaches its `at`, and stays on while the level is there:

```toml
# config/ratchets/radiation.toml
[[payoff.thresholds]]
at = 3
text = '''**Nausea.** \[-] on Strength checks.'''

[[payoff.thresholds]]
at = 6
text = '''**Hair loss, bleeding gums.** Lose *[1d5] Health* each day.'''

[[payoff.thresholds]]
at = 10
text = '''**Organ failure.** Make a *Death Save* every day without treatment.'''
```

Two steps at the same level are refused. `\[-]` is escaped so that markup doesn't try to read `[-]`, Mothership's disadvantage, as dice.

## Commands

| Command | What it does |
|---|---|
| `check ratchet` | Roll its check against its level. `*/ratchet` checks every player's copy |
| `push ratchet n` | Raise its level by `n`, a number or dice such as `1d10`. `*/ratchet` moves every player's copy |
| `pull ratchet n` | Lower its level by `n`, stopping at its floor. `*/ratchet` moves every player's copy |
| `effects ratchet` | What it has done: each row hit, or the steps in force |
| `refill ratchet` | Back to its floor, with no hits recorded |
| `reset ratchet` | Back to how its file has it |
| `tables` | Lists every ratchet with its level, and its floor if it has one |

Names can be abbreviated, as they can everywhere else. Using a ratchet where a bag or table is expected, or the other way round, gets a hint and changes nothing:

```text
> draw alice/bends
alice/bends is a ratchet, `check alice/bends` rolls against its level
> check rumours
rumours is not a ratchet, `draw rumours` draws from it
```

### Checking

```text
> check alice/bends
alice/bends: rolled 61 against 60, safe
> check alice/bends
alice/bends: rolled 43 against 60: Paranoid Android. The others are fake and are watching you. Nearby crewmembers make Fear Saves at [-].
> check alice/bends
alice/bends: rolled 12 against 60: Memory Lapse. You can't recall certain details about your past. Gain 7 Bends.
> check alice/bends
alice/bends: rolled 7 against 60, already used up: Increased Empathy. Gain 1 Stress every time you see/hear an android die.
```

A Bends Check for the whole crew, for example when the session begins, is `check */bends`, with a roll for each player. See [Players](players.md#every-player-at-once).

Dice in an effect are rolled when it comes up, so "Gain *[1d10] Bends*" shows as "Gain 7 Bends". Only a hit is recorded and saved. A safe roll changes nothing. `check` on a thresholds ratchet says it has no check, because its effects follow its level.

### Moving the level

```text
> push bob/bends 1d10
bob/bends: 1d10 = 2, level 5 → 7
> pull bob/bends 1d5
bob/bends: 1d5 = 3, level 7 → 5
> pull bob/bends 100
bob/bends: 100 = 100, level 5 → 5
```

The amount is rolled once for each ratchet it moves. A pull stops at the floor, so Bob's Bends never drops below 5. For The Bends as written:

- `push */bends 1d10` when the crew enters THE DEEP, and for every 24 hours they stay there. Every player's copy gets a roll of its own. Use `push alice/bends 1d10` when only one crewmember goes in.
- `pull */bends 1d5` for every week spent away.

[Players](players.md#every-player-at-once) has more on `*/`.

### What it has done

`effects` lists every row a check has hit, in roll order, with how many times it applied:

```text
> effects alice/bends
alice/bends: level 60
  1×  Increased Empathy. Gain 1 Stress every time you see/hear an android die. (came up 2 times, used up)
  1×  Memory Lapse. You can't recall certain details about your past. Gain 1d10 Bends.
  1×  Roko's Basilisk. If you do what Monarch (pg. 8) wants it will copy your consciousness into an android and let you live forever. Get brainscanned (pg. 5) ASAP and listen for commands.
  2×  Paranoid Android. The others are fake and are watching you. Nearby crewmembers make Fear Saves at [-].
```

The dice are shown as written (`1d10`), not rolled again. A fresh roll would show a number the table never saw. A row that came up again after using up its `uses` says so.

For thresholds, `effects` lists the steps in force at the current level:

```text
> effects radiation
radiation: level 7
  Nausea. [-] on Strength checks.
  Hair loss, bleeding gums. Lose 1d5 Health each day.
```

`effects` only reads, so it never saves.

### Putting it back

| | One ratchet, by name | No name |
|---|---|---|
| `refill` | Back to its floor, with no hits recorded | Leaves ratchets alone, because a bare refill is for bags and tables |
| `reset` | Back to how its file has it | Everything, ratchets and players included |

```text
> refill alice/bends
alice/bends is back to level 0 with no hits recorded
> reset bob/bends
bob/bends is back to how its files have it
```

## The Bends as shipped

`config/ratchets/bends.toml` follows the book's table, with these choices:

- **`1d100-1` is the d100.** Mothership reads a d100 as 00-99, and `1d100` would roll 1-100.
- **The floor is 5**, because the Bends never drops below 5 unless the crewmember kept their Trinket. A player who kept it starts at `level = 0`, `floor = 0`. See [Players](players.md).
- **Lasting conditions apply once.** Increased Empathy, Fraternity, Copycats, Roko's Basilisk and "You are actually an android" have `uses = 1`. The other rows apply every time they come up.
- **A roll equal to the score hits.** The book says to roll *under* your Bends, but `at-or-under` also hits on a roll equal to it, so a score of 5 is a 6% chance rather than 5%.

## When a file is refused

A ratchet file that doesn't make sense stops the program, naming the file:

- The rows of a check don't cover every roll its die can make.
- The die isn't a dice expression, or can roll below 0.
- A row has `uses = 0`.
- Two threshold steps are at the same level.
- The level starts below the floor:

```text
level 3 is below the floor of 5, raise `level` or lower `floor` for key "default.ratchets.bends" in …/config/ratchets/bends.toml TOML file
```

A ratchet can't share its name with a bag or table either, because the prompt couldn't tell them apart:

```text
…/tables/radiation.toml, …/ratchets/radiation.toml: one name for more than one file, which the prompt can't tell apart, rename all but one
```
