# ttrpg-engine

[![CI](https://github.com/LorenzoPrinsloo/ttrpg-engine/actions/workflows/ci.yml/badge.svg)](https://github.com/LorenzoPrinsloo/ttrpg-engine/actions/workflows/ci.yml)

A terminal table roller for running [Mothership](https://www.mothershiprpg.com/) as the Warden. You describe weighted **bags** and ranged **tables** in TOML files, then draw from them in an interactive shell or with one-shot commands. **Ratchets** track scores like The Bends that climb as the crew is exposed, with each **player** keeping their own copy. Entry text can include dice (`[1d10]`) and styling, and each game is saved as a named session, so the bag remembers what has already come out and each player's Bends stays where it was.

Underneath it is a small study in *kinds of randomness*: dice that forget, bags that remember, and the mechanics that horror games build on top of them. [Kinds of random](#kinds-of-random) explains each, with charts.

## Quick start

```sh
cargo run                                   # interactive shell
cargo run -- draw encounters                # draw once and exit
cargo run -- roll 2d6+3                     # roll a dice expression
cargo run -- check alice/bends              # roll Alice's Bends check
cargo run -- --session derelict draw art 3  # three draws, saved in the "derelict" session (see Sessions)
```

```text
> tables
Bags
  artifacts    100 left  unique
  encounters    10 left
Tables
  rumours        5 rows
Ratchets
Players
  alice/bends level 0
  bob/bends   level 5, floor 5
> draw encounters
encounters: 5 Former CLOUDBANK Research Scientist(s)
> push bob/bends 1d10
bob/bends: 1d10 = 2, level 5 → 7
```

| Command | What it does |
|---|---|
| `tables` | Everything loaded: how much is left in each bag and table, and each ratchet's level |
| `draw table [n]` | Draw `n` items (default 1). Names can be abbreviated |
| `check ratchet` | Roll a ratchet's check against its level. `check */bends` checks every player's copy |
| `push ratchet n` / `pull ratchet n` | Raise or lower a ratchet's level by a number or dice, such as `1d10`. `push */bends 1d10` moves every player's copy |
| `effects ratchet` | What a ratchet has done: each row it has hit, or the steps in force |
| `refill [table]` | Put everything back, in one table or all of them. A ratchet goes back to its floor, but only when named |
| `reset [table]` | Go back to how the file has it, in one table or all of them |
| `roll 2d6+3` | Roll a dice expression |
| `render markup` | Preview a markup string |
| `history` | The commands that changed this session, numbered |
| `rewind n` | Go back to just after command `n` (`0` for the start), keeping the log as it was |
| `checkpoint name` | Name this point, such as the end of a game night, to come back to with `rewind name` from anywhere |
| `checkpoints` | Every checkpoint, with when it was made |
| `seed` | The seed this session began from, to play it again with `--seed` |
| `quit` | Leave (ctrl-D works too) |

## Bags and tables

Files live in `config/bags/` and `config/tables/`. `MOTHERSHIP_TABLES` points the program at another config directory.

**A bag** holds entries in proportion to their ratios, which add up to 1.0. It works like marbles: drawing takes a marble out until the bag is empty or refilled. With `unique = true`, drawing an entry removes every copy of it.

```toml
# config/bags/encounters.toml: 1 + 3 + 3 + 2 + 1 = 10 marbles
[[items]]
ratio = 0.1
text = '''A Diver'''

[[items]]
ratio = 0.3
text = '''[1d10] Escaped Child Android(s)'''
```

Ratios count in hundredths and are reduced by their greatest common divisor, so `0.1 / 0.3 / 0.3 / 0.2 / 0.1` becomes a bag of ten.

**A table** maps number ranges to rows, like a printed d10 or d100 table. Every draw is a fresh roll over the whole range, and a roll that lands in a gap between ranges is rolled again. With `unique = true`, each row can come up only once until the table is refilled.

```toml
# config/tables/rumours.toml: rolls 1-10
[[rows]]
range = "1-3"
text = '''The **reactor** shudders. Everyone Close takes {red|[1d5] Stress}.'''

[[rows]]
range = "10"
text = '''{bright cyan|**Something answers.**} Make a *Fear Save*.'''
```

## Ratchets and players

A **ratchet** is a score that climbs, and what that score leads to. Its file in `config/ratchets/` gives it either a **check**, a die rolled against the level that looks a hit up in rows, or **thresholds**, steps that switch on as the level passes them. Each row can be limited to a number of `uses`, so a lasting condition such as "Paranoid Android" doesn't apply twice.

```toml
# config/ratchets/bends.toml (shortened)
level = 5
floor = 5   # never drops below 5

[payoff.check]
die = "1d100-1"           # Mothership's d100, read 00-99
trigger = "at-or-under"

[[payoff.check.rows]]
range = "00-09"
text = '''**Increased Empathy.** Gain *1 Stress* every time you see/hear an android die.'''
uses = 1
```

A **player** file in `config/players/` gives that person their own copy of the ratchets it names, starting wherever their character does:

```toml
# config/players/alice.toml
[ratchets.bends]
level = 0   # she kept her Trinket
floor = 0
```

Each copy is then named `player/ratchet` at the prompt, as in `check alice/bends`. **[Ratchets guide](docs/ratchets.md)** covers both kinds of payoff, every command and how The Bends is set up. **[Players guide](docs/players.md)** covers player files, shared versus per-player ratchets, and how copies are saved.

## Markup

Entry text can be styled, coloured and include dice. This is real output from the `render` command:

![Markup examples with colours and styles](docs/images/markup-colours.svg)

| Syntax | Result |
|---|---|
| `**text**`, `*text*`, `__text__` | bold, italic, underline |
| `{red\|text}` | coloured text: terminal colours, `grey`, `orange`, `pink`, `brown` or hex |
| `[2d6+3]` | a dice expression, rolled each time the entry is shown |
| `\x` | the next character, literally |

Anything malformed is shown as written, so a typo in a file never stops the game. **[Markup guide](docs/markup.md)** covers nesting rules, every colour, dice, escapes and more examples.

## Sessions

Each game is saved as a named session, so a bag remembers what has come out between game nights:

```sh
ttrpg-engine --session derelict draw encounters             # saved in derelict.json
ttrpg-engine draw encounters                                # the "default" session
ttrpg-engine --session repro --seed 42 draw encounters 3    # a new session from seed 42
```

The session saves after every command that changes something (a draw, a push or pull, a refill or a reset, or anything that rolls dice) and does so atomically, so a crash never leaves half a file. Its random choices all come from one generator saved with it, so the same seed and commands always give the same game; `seed` shows a session's seed, to play it again. Each change is also written to a log first: `history` lists it, `rewind 3` goes back to just after the third command, `checkpoint end of night 1` names a point to come back to, and a log is enough to replay a game for a bug report. If you edit a config file between sessions, whatever it defines starts fresh from the file, with a note. A session file that can't be read stops the program rather than being overwritten. **[Sessions guide](docs/sessions.md)** covers seeds, the log, where sessions are kept, the file format, `refill` versus `reset`, starting a bag part-drawn, and what happens when files change.

## Kinds of random

### Dice forget

A d100 roll of doubles (11, 22 … 99, 00) is an encounter: 10 outcomes out of 100, so **10% per check**. That's the same odds as rolling a 1 on a d10, but it feels more dramatic at the table. Each roll is independent: the dice don't know what happened last time.

Adding dice changes the *shape* of the result, not just its range. One die is flat; two make a triangle; three make a bell:

![Distributions of 1d20, 2d6, 3d6 and 2d10](docs/images/dice-sums.svg)

### Bags remember

Independence makes the 10% lumpy. Over ten checks, 35% of the time there's no encounter at all, and a quarter of the time there are two or more. A *shuffle bag* fixes the rate: ten tokens, one marked "encounter", drawn without replacement and reshuffled when empty. There's exactly one encounter per ten checks; only *when* it happens is random.

![Encounters in 10 checks: independent rolls versus a shuffle bag](docs/images/encounters-per-ten.svg)

Both average one encounter in ten, but the gaps between encounters differ completely. With dice, the most likely gap is one check (back-to-back encounters), and droughts can run past 30. A bag can never go more than 19 checks without one. A *pity timer* (odds that climb after every miss and reset on a hit) bunches the gaps around ten:

![Gaps between encounters for dice, a shuffle bag and a pity timer](docs/images/encounter-gaps.svg)

The cost of memory is that players can read it. After a quiet stretch, dice are still at 10%, but a bag is *due*: after nine quiet checks the next one is certain. Knowing a bag's state tells players when they're safe, so they can fire guns right after an encounter. That's why stateless dice suit horror: silence stays scary, instead of turning into bookkeeping.

![Chance of an encounter on the next check after a quiet stretch](docs/images/due-effect.svg)

This engine has both. **Tables** roll fresh every time, like dice. **Bags** remember: their state pushes outcomes back toward the ratios. A **unique bag** goes further: once something is found it's gone, so the rare entries become more likely as the common ones run out. In the artifacts bag, a 1-in-100 find has turned up in 62% of games by the 30th draw, against 26% with fresh rolls:

![A rare artifact in a unique bag versus independent rolls](docs/images/unique-bag.svg)

### Ratchets and pressure vessels

Horror games stack mechanics that remember in the other direction:

- **A ratchet** (Mothership's The Bends, clocks, radiation tracks) accumulates exposure, and consequences switch on at fixed thresholds. There's no roll between you and the payoff: it's a question of *when*, never *if*. (The engine's ratchets can also roll a check against the score, as *Gradient Descent*'s Bends does. That puts a spark back in, halfway to a vessel.)
- **A pressure vessel** (Stress + Panic) accumulates stress too, but the payoff needs a spark: a panic check, where the roll fails if it's at or under your stress. Higher stress makes failure likelier *and* worse, and bad results add more stress, so failure feeds on itself.

![When the horror pays off: a ratchet versus pressure vessels](docs/images/ratchet-vs-vessel.svg)

The model is 20 story beats, starting at stress 2. Each beat may add stress (30%, 50% or 70% of the time, by crew) and may call a panic check (15%, 25% or 35%). A panic happens when 2d10 is at or under the current stress, and a roll of 10 or more adds stress. By the last beat, a panic has happened in 32% of cautious sessions, 72% of standard ones and 95% of meat-grinder ones. The ratchet adds exposure 60% of the time and pays off at 10. It's silent for the first half of the session, then near-certain by the end (87%).

The curves show two kinds of horror. The vessel is jump-scare logic: it could go off at any moment, and the longer it hasn't, the worse it will be. The ratchet is doom logic: nothing is wrong yet, and you know exactly why that won't last.

### One urn, three rules

Every mechanic above is an *urn*, a bag of tokens. The only difference between them is what happens to a token after it's drawn:

- **Don't put it back:** a shuffle bag. It *converges*: 20 draws from 10 red and 10 blue are always exactly 10 red.
- **Put it back:** dice. Independent, a bell around the average.
- **Put it back plus another of the same colour:** a *Pólya urn*. Rich get richer: early luck snowballs, and any split is about as likely as any other.

![Twenty draws under three replacement rules](docs/images/urns.svg)

### Two axes

So randomness isn't a single line from stateless to stateful. One axis is *how much* a mechanic remembers. The other is *which way* that memory pushes. Bags and pity timers spend memory to make the world fair. Vessels and Pólya urns spend it to make the world vindictive. Threshold ratchets drop the dice entirely and keep only the memory.

![Mechanics placed by memory and feedback](docs/images/memory-plane.svg)

The filled points are what the engine does today; the rest are on the [TODO list](TODO.md).

The charts are computed exactly, or simulated with fixed seeds, by `docs/charts/generate.py` (Python 3.11+, standard library only). Where a chart shows the engine, the script follows the engine's rules. To redraw them:

```sh
python3 docs/charts/generate.py
```

## Development

```sh
cargo test                 # unit tests, property tests and end-to-end tests of the binary
cargo clippy --all-targets # with the extra lints in Cargo.toml's [lints] table
cargo fmt --check
ast-grep scan              # house rules clippy can't check, in lints/rules/ (brew install ast-grep)
make fix                   # apply clippy's, cargo's and ast-grep's automatic fixes, then rustfmt
```

Besides unit and end-to-end tests, [proptest](https://proptest-rs.github.io/proptest/) property tests check the randomness, among other things:
- Bags hold their ratios and give back every marble when drawn empty.
- Unique bags and tables never repeat before a refill.
- Tables draw rows in proportion to their width.
- Dice always roll within their bounds.
- Any text at all parses as markup without crashing.

CI runs all three commands on every push. Coding conventions are in [CLAUDE.md](CLAUDE.md).

The images in the docs are generated: `python3 docs/charts/generate.py` draws the probability charts, and `python3 docs/charts/markup.py` (after `cargo build`) runs the markup examples through the binary.

## Licence

[GPL-3.0](LICENSE)
