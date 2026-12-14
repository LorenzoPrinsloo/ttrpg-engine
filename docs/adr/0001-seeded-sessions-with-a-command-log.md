# ADR 0001: Seeded sessions with a write-ahead command log

Status: accepted, 2026-12-14. Spec: [seeded sessions](../design/seeded-sessions.md).

## Context

Every random choice comes from `rand::rng()`, which the operating system seeds
and nobody records. A reported state can't be reproduced, tests can only check
statistics, and a session has no history to step back through. We want
reproducible sessions, replay to a chosen offset, and bug reports that can be
opened and stepped through.

## Decision

1. **One seeded generator per session.** It's `rand::rngs::Xoshiro256PlusPlus`,
   saved with the session along with the seed it began from, and every random
   choice takes its numbers from it, passed down as `&mut impl Rng`. A new
   session takes a random seed from the operating system unless `--seed` gives
   one. The player can always see the seed, so any game can be played again.
2. **Log commands, not outcomes.** Each command that changed the session is
   appended to a write-ahead log before the session file is saved. Replay feeds
   the commands back through the same deterministic state machine:
   (session, generator, command) → (session, generator). That's the shape of a
   command topic consumed by a state machine. The seeded generator is what makes
   the machine deterministic.
3. **Replay only within one version.** A log replays only with the program
   version and config files that wrote it. A version change or an edited config
   file starts a new segment from the current state. Old segments are archived,
   never migrated.
4. **Check every replayed step.** Each command records a fingerprint of the
   session after it. Replay stops at the first mismatch rather than quietly
   building a different state.

## Alternatives considered

- **Log outcomes** ("drew `alien` from `encounters`"). These replay without any
  randomness and survive upgrades, but every command needs its own event type,
  with its effects written down twice: in the code, and in the log format.
  Cross-version replay is the only thing it buys, and we don't need it.
- **`StdRng` or `SmallRng`.** rand may swap either one's algorithm in any
  release, so a saved state could mean something else after `cargo update`.
- **`ChaCha8Rng`.** It's portable, and unpredictable even to someone watching
  its output. That buys nothing for dice, and it needs rand's `chacha` feature,
  which adds a crate.
- **Save only the seed.** Resuming would mean replaying the whole history, and a
  damaged log would lose the session. Saving the generator's state resumes
  directly.
- **Migrate old logs to new versions.** The cost grows with every version, for
  little use in a table roller.

## Consequences

- The same seed, version and config give the same results. That makes exact
  tests, reproducible bug reports and `rewind` possible.
- Restarting is no longer a reroll.
- Rolling dice changes the session. `roll`, `render` with dice, and a `check`
  that rolls safe now save, and are recorded.
- Anything else that varies between runs is a determinism bug: `HashMap`
  iteration order (bags are fixed as part of this), the clock, the environment.
  The fingerprint check catches these, but only when a log is replayed.
- Changing how anything draws, or upgrading rand, can change results for the
  same seed. Bump the program version when that happens. If it's missed,
  replaying an older log fails loudly at the first differing command.
- The session file moves to format 3. Format 2 files are migrated on load.
- rand gains its `serde` feature in `Cargo.toml`. That adds no new crate, since
  serde is already a dependency. Accepting this ADR approves it.
- Each session gains a log file and archived segments beside its session file.
