# Players

A player is one person at the table, with their own copies of [ratchets](ratchets.md). Each crewmember's Bends climbs on its own, from wherever their character starts, and checking one player's copy never touches anyone else's.

## A player file

Each player is one file in `config/players/`, and the file name is how they're named at the prompt. Each `[ratchets.<name>]` table gives them their own copy of `config/ratchets/<name>.toml`:

```toml
# config/players/alice.toml
[ratchets.bends]
level = 0   # she kept her Trinket, so her Bends starts at 0
floor = 0   # and can drop back to 0
```

```toml
# config/players/bob.toml
[ratchets.bends]   # no Trinket: starts as bends.toml has it, at 5 with a floor of 5
```

`level` and `floor` set where this player's copy starts. Anything left out comes from the ratchet's own file. An empty player file is a player with no ratchets.

The shipped `alice.toml` and `bob.toml` are mock players. Rename them, or replace them with your crew.

### Shared or per player

**A ratchet any player names is theirs alone.** Its file becomes the template for every player's copy, and there's no shared copy beside them:

```text
> check bends
"bends" is kept per player, name one: alice/bends, bob/bends
```

A ratchet no player names stays shared. That suits something the whole crew faces, such as a ship's alarm.

## Naming a player's copy

Write `player/ratchet` in any ratchet command: `check`, `push`, `pull`, `effects`, `refill` and `reset`. Each half can be abbreviated:

```text
> push b/b 1d10
bob/bends: 1d10 = 4, level 5 → 9
> check alice/bends
alice/bends: rolled 43 against 60: Paranoid Android. The others are fake and are watching you. Nearby crewmembers make Fear Saves at [-].
> check carol/bends
no player called "carol", `tables` lists them
```

### Every player at once

`push`, `pull` and `check` also take `*/ratchet`, which applies to every player's copy of it. Each copy gets a roll of its own, because each crewmember rolls for their own Bends:

```text
> push */bends 1d10
alice/bends: 1d10 = 1, level 0 → 1
bob/bends: 1d10 = 7, level 5 → 12
> pull */bends 1d5
alice/bends: 1d5 = 3, level 1 → 0
bob/bends: 1d5 = 3, level 12 → 9
> check */bends
alice/bends: rolled 20 against 0, safe
bob/bends: rolled 2 against 45: Increased Empathy. Gain 1 Stress every time you see/hear an android die.
```

`check */bends` is a Bends Check for the whole crew, for example when the session begins. Players who don't carry the ratchet are left out, and the ratchet's name can be abbreviated (`*/b`). As a one-shot command, quote it so your shell doesn't expand the `*` itself: `ttrpg-engine check '*/bends'`. `effects`, `refill` and `reset` don't take `*/` yet.

### Listing them

`tables` lists every copy under Players:

```text
Players
  alice/bends level 0
  bob/bends   level 5, floor 5
```

## Saving

Each player's copies are saved with the session, with their level and hits. A copy only comes back if *both* its player file and its ratchet's file are unchanged since the save. If either has changed, it starts from its files, with a note:

```text
players/alice.toml changed since the last save, alice/bends starts as its files have it
```

So editing a player's file, for example to lower their floor when they lose their Trinket, starts their copies over.

A player is saved differently from bags and tables. Their file only names the ratchets and where they start, while the session keeps each whole copy. [Sessions](sessions.md#whats-in-a-session-file) shows the format.

When you add the first player file that names a ratchet, a session saved before that still holds the shared copy, which now has nowhere to go:

```text
ratchets/bends.toml is now kept per player, the saved shared bends is dropped
```

## When a player file is refused

A player file that names a ratchet with no file of its own stops the program:

```text
…/config/players/carol.toml: there is no ratchets/bendz.toml for the ratchet "bendz", add one or fix the name
```

So does a copy that starts below its floor:

```text
…/config/players/alice.toml: bends: level 3 is below the floor of 5, raise `level` or lower `floor`
```

## Not yet

- **`effects` for the whole crew**, as `effects */bends`. For now, only `push`, `pull` and `check` take `*/`.
- **Other player state**, such as stress or items. Ratchets are all a player holds for now.

Both are on the [TODO list](../TODO.md#players).
