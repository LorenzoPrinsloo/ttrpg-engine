use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display};
use std::io::{self, BufRead, Write};

use colored::Colorize;

use crate::modules::bags::Bag;
use crate::modules::config::Tables;
use crate::modules::draw::Draw;
use crate::modules::encounters::Encounter;
use crate::modules::generator::Generator;
use crate::modules::markup::{self, DiceExpr};
use crate::modules::persistence::{Entry, Log, Position, Reason, Record, Segment, SessionFile};
use crate::modules::players::Player;
use crate::modules::ratchets::{Effects, Outcome, Ratchet, RowHits};
use crate::modules::tables::Table;
use crate::modules::track::{Moved, Track};

// `writeln!` to the given output: the shell's `println!`. Nobody is left to
// tell when the output has gone, as when it is piped into `head`, so a
// failed write is dropped where `println!` would panic.
macro_rules! say {
    ($out:expr) => {{
        writeln!($out).ok();
    }};
    ($out:expr, $($arg:tt)*) => {{
        writeln!($out, $($arg)*).ok();
    }};
}

const HELP: &str = "\
**tables**          the tables loaded, how much is left in each, and ratchet levels
**draw** *table* [n]  draw n items, default 1; table names can be abbreviated
**check** *ratchet*   roll a ratchet's check against its level
**effects** *ratchet* what a ratchet has done: the rows it has hit, or its steps in force
**push** *ratchet n*  raise a ratchet's level by n, a number or dice such as 1d10
**pull** *ratchet n*  lower a ratchet's level by n, stopping at its floor
**refill** [*table*]  put everything back, every table if none is named
**reset** [*table*]   back to how its file has it, every table if none is named
**roll** *2d6+3*      roll a dice expression
**render** *markup*   preview a markup string
**history**         the commands that changed this session, numbered
**rewind** *n*        back to just after command n, or the start for 0
**quit**            leave, as does ctrl-D

A player's own copy of a ratchet is named *player/ratchet*, as in **check** *alice/bends*.
**push**, **pull** and **check** also take \\*/*ratchet* for every player's copy, each rolled on its own.";

// Runs a session over `current`: the config with any saved session laid
// over it, drawing from the given `generator` and adding to `log`. With
// `args` it runs them as a single command and exits; otherwise it prompts
// until `quit` or end of input. `original` is the config as its files have
// it, for `reset` to go back to. `save` is handed what to add to the log and
// the session to save after every command that changed something, so
// quitting any way at all loses nothing.
pub(crate) fn run(
    current: Tables,
    original: Tables,
    generator: Generator,
    mut log: Log,
    args: &[String],
    mut save: impl FnMut(Record<'_>, &SessionFile),
) {
    let mut session = Session::new(current, original, generator, io::stdout());

    if !args.is_empty() {
        session.step(&args.join(" "), &mut log, &mut save);
        return;
    }

    say!(
        session.out,
        "{}",
        markup::render_unrolled("**Mothership tables.** *help* lists the commands.")
    );
    session.list();

    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        write!(session.out, "> ").ok();
        session.out.flush().ok();

        match lines.next() {
            Some(Ok(line)) => {
                let flow = session.step(&line, &mut log, &mut save);

                if flow == Flow::Quit {
                    break;
                }
            }
            Some(Err(error)) => {
                eprintln!("{error}");
                break;
            }
            // ctrl-D: the newline leaves the terminal prompt on its own line.
            None => {
                say!(session.out);
                break;
            }
        }
    }
}

#[derive(PartialEq)]
enum Flow {
    Continue,
    Quit,
}

// A replayed command that didn't leave the session as the log says it did.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Diverged {
    offset: usize,
    command: String,
}

impl Display for Diverged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { offset, command } = self;
        write!(f, "replay differs from the log at {offset} ({command})")
    }
}

impl std::error::Error for Diverged {}

// Which way `push` and `pull` move a ratchet's level.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Direction {
    Up,
    Down,
}

struct Session<W> {
    current: Tables,
    original: Tables,
    // Every random choice the commands make comes from here.
    generator: Generator,
    // Whether a draw, check, push, pull, refill or reset reached anything
    // since the last save. Rolling dice is a change too, but `step` sees
    // that from the generator.
    changed: bool,
    // Where the commands' output goes.
    out: W,
}

// The one bag, table or ratchet a name resolved to. Borrowing it here rather
// than handing back a key keeps the lists from being mixed up.
enum Found<'s> {
    Bag(&'s str, &'s mut Bag<Encounter>),
    Table(&'s str, &'s mut Table<Encounter>),
    Ratchet(Label<'s>, &'s mut Ratchet<Encounter>),
}

// How a ratchet is named: `bends` when it is shared, `alice/bends` for a
// player's own copy.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
struct Label<'s> {
    player: Option<&'s str>,
    ratchet: &'s str,
}

impl Display for Label<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { player, ratchet } = self;
        match player {
            Some(player) => write!(f, "{player}/{ratchet}"),
            None => write!(f, "{ratchet}"),
        }
    }
}

// The commands take the session apart, so a name can borrow its entry from
// `current` while they roll with `generator` and write to `out`.
impl<W: Write> Session<W> {
    // The loader has already refused a name used twice, so every entry can be
    // reached by name.
    fn new(current: Tables, original: Tables, generator: Generator, out: W) -> Self {
        Self {
            current,
            original,
            generator,
            changed: false,
            out,
        }
    }

    // Runs the given `line`, then, if it changed anything, adds it to `log`
    // and saves. Rolling dice counts, whatever came of the roll: the
    // generator has moved on, and a restart has to carry on from where it
    // got to.
    fn step(
        &mut self,
        line: &str,
        log: &mut Log,
        save: &mut impl FnMut(Record<'_>, &SessionFile),
    ) -> Flow {
        let line = line.trim();

        // Commands on the log itself, which replay never sees: they are not
        // recorded, so `command` doesn't know them.
        match words(line) {
            ("history", _) => {
                history(log.segment(), &mut self.out);
                return Flow::Continue;
            }
            ("rewind", rest) => {
                self.rewind(rest, log, save);
                return Flow::Continue;
            }
            _ => {}
        }

        let before = self.generator.clone();
        let flow = self.command(line);

        if std::mem::take(&mut self.changed) || self.generator != before {
            let position = log.segment().next_position();
            let unplaced = SessionFile::capture(&self.current, &self.generator);
            let entry = Entry {
                offset: position.offset,
                command: line.to_string(),
                state: unplaced.state(),
            };
            save(log.push(entry), &unplaced.at(position));
        }
        flow
    }

    // `rewind <offset>`: back to just after the given offset, by replaying
    // the segment from its start. Nothing is lost: the segment is archived as
    // it was, and a new one carries on with the commands up to there.
    fn rewind(
        &mut self,
        rest: &str,
        log: &mut Log,
        save: &mut impl FnMut(Record<'_>, &SessionFile),
    ) {
        let Ok(offset) = rest.parse() else {
            say!(
                self.out,
                "cannot rewind: give an offset from `history`, or 0 for the start"
            );
            return;
        };
        let Segment { header, entries } = log.segment();
        let end = entries.len();
        if offset > end {
            say!(self.out, "cannot rewind to {offset}: the log ends at {end}");
            return;
        }

        let kept = &entries[..offset];
        let start = &header.start;
        let fresh = {
            let mut fresh = self.original.clone();
            start.clone().restore(&mut fresh);
            fresh
        };
        let (current, generator) =
            match replay(fresh, start.generator.clone(), &self.original, kept) {
                Ok(replayed) => replayed,
                Err(diverged) => {
                    say!(self.out, "cannot rewind: {diverged}");
                    return;
                }
            };

        let what = kept
            .last()
            .map_or_else(|| "the start".to_string(), |entry| entry.command.clone());
        let rewound = Segment {
            entries: kept.to_vec(),
            ..Segment::new(header.segment + 1, Reason::Rewind, start.clone())
        };
        let position = Position {
            segment: rewound.header.segment,
            offset,
        };

        self.current = current;
        self.generator = generator;
        let file = SessionFile::capture(&self.current, &self.generator).at(position);
        save(log.replace(rewound), &file);
        say!(self.out, "rewound to {offset} ({what})");
    }

    // The commands replay can run: those on the session's tables.
    fn command(&mut self, line: &str) -> Flow {
        let (head, rest) = words(line);

        match head {
            "" => {}
            "help" | "?" => say!(self.out, "{}", markup::render_unrolled(HELP)),
            "tables" | "ls" => self.list(),
            "draw" | "d" => self.draw(rest),
            "check" => self.check(rest),
            "effects" => self.effects(rest),
            "push" => self.shift(rest, Direction::Up),
            "pull" => self.shift(rest, Direction::Down),
            "refill" => self.refill(rest),
            "reset" => self.reset(rest),
            "roll" => roll(rest, &mut self.generator, &mut self.out),
            "render" => say!(self.out, "{}", markup::render(rest, &mut self.generator)),
            "quit" | "exit" | "q" => return Flow::Quit,
            _ => say!(self.out, "unknown command {head:?}, try `help`"),
        }

        Flow::Continue
    }

    fn list(&mut self) {
        let Tables {
            bags,
            tables,
            ratchets,
            players,
            hashes: _,
        } = &self.current;

        say!(self.out, "Bags");
        for (name, bag) in bags {
            say!(self.out, "{}", row(name, bag));
        }

        say!(self.out, "Tables");
        for (name, table) in tables {
            say!(self.out, "{}", row(name, table));
        }

        say!(self.out, "Ratchets");
        for (name, ratchet) in ratchets {
            say!(self.out, "{}", level_row(name, ratchet));
        }

        say!(self.out, "Players");
        for (player, Player { ratchets }) in players {
            for (name, ratchet) in ratchets {
                say!(
                    self.out,
                    "{}",
                    level_row(&format!("{player}/{name}"), ratchet)
                );
            }
        }
    }

    // `draw <name> [count]`
    fn draw(&mut self, rest: &str) {
        let (name, count) = split_count(rest);
        let Self {
            current,
            original: _,
            generator,
            changed,
            out,
        } = self;

        match resolve(current, name, out) {
            Some(Found::Bag(name, bag)) => draw_from(name, bag, count, generator, out),
            Some(Found::Table(name, table)) => draw_from(name, table, count, generator, out),
            Some(Found::Ratchet(label, _)) => {
                say!(
                    out,
                    "{label} is a ratchet, `check {label}` rolls against its level"
                );
                return;
            }
            None => return,
        }
        *changed = true;
    }

    // `check <name>`: rolls a ratchet's check against its level, or each
    // player's copy for `*/ratchet`. Only a hit is recorded, though a miss
    // that rolled dice still saves, for the generator.
    fn check(&mut self, name: &str) {
        let Self {
            current,
            original: _,
            generator,
            changed,
            out,
        } = self;

        let ratchets = resolve_ratchets(current, name, out);
        // Counted rather than `any`, which would stop at the first hit.
        let recorded = ratchets
            .into_iter()
            .map(|(label, ratchet)| roll_check(label, ratchet, generator, out))
            .filter(|recorded| *recorded)
            .count();
        if recorded > 0 {
            *changed = true;
        }
    }

    // `effects <name>`: what a ratchet has done so far. Only looks, so it
    // never saves.
    fn effects(&mut self, name: &str) {
        let Self {
            current,
            original: _,
            generator: _,
            changed: _,
            out,
        } = self;

        match resolve(current, name, out) {
            Some(Found::Ratchet(label, ratchet)) => {
                say!(out, "{}: {}", label.to_string().red(), level_text(ratchet));
                print_effects(ratchet, out);
            }
            Some(Found::Bag(name, _) | Found::Table(name, _)) => {
                say!(out, "{name} is not a ratchet, `draw {name}` draws from it");
            }
            None => {}
        }
    }

    // `push <name> <amount>` and `pull <name> <amount>`, where the amount is a
    // number or a dice expression, rolled once for each ratchet it moves.
    fn shift(&mut self, rest: &str, direction: Direction) {
        let Self {
            current,
            original: _,
            generator,
            changed,
            out,
        } = self;

        let Some((name, expr)) = rest.rsplit_once(' ') else {
            say!(out, "name a ratchet and how far, as in `push bends 1d10`");
            return;
        };
        let Some(dice) = DiceExpr::parse(expr) else {
            say!(out, "{expr:?} is not a dice expression, try `1d10` or `3`");
            return;
        };

        let ratchets = resolve_ratchets(current, name.trim(), out);
        // Counted rather than `any`, which would stop at the first to move.
        let moved = ratchets
            .into_iter()
            .map(|(label, ratchet)| {
                let rolled = dice.eval(generator);
                move_level(label, ratchet, expr, rolled, direction, out)
            })
            .filter(|moved| *moved)
            .count();
        if moved > 0 {
            *changed = true;
        }
    }

    // `refill [name]`, or everything when no name is given.
    fn refill(&mut self, name: &str) {
        let Self {
            current,
            original: _,
            generator: _,
            changed,
            out,
        } = self;

        if name.is_empty() {
            for (name, bag) in &mut current.bags {
                refill_one(name, bag, out);
            }
            for (name, table) in &mut current.tables {
                refill_one(name, table, out);
            }
            *changed = true;
            return;
        }

        match resolve(current, name, out) {
            Some(Found::Bag(name, bag)) => refill_one(name, bag, out),
            Some(Found::Table(name, table)) => refill_one(name, table, out),
            // Only by name: a bare `refill` is for the tables, and leaves
            // ratchets where the game has put them.
            Some(Found::Ratchet(label, ratchet)) => {
                ratchet.clear();
                say!(
                    out,
                    "{label} is back to level {} with no hits recorded",
                    ratchet.level()
                );
            }
            None => return,
        }
        *changed = true;
    }

    // `reset [name]`, or everything when no name is given. Unlike `refill`,
    // which puts every entry back, this goes back to the file: one that
    // starts with `remaining` or `used` set starts that way again.
    fn reset(&mut self, name: &str) {
        let Self {
            current,
            original,
            generator: _,
            changed,
            out,
        } = self;

        if name.is_empty() {
            *current = original.clone();
            *changed = true;
            say!(out, "everything is back to how its file has it");
            return;
        }

        match resolve(current, name, out) {
            Some(Found::Bag(name, bag)) => {
                let file = original.bags.get(name);
                *bag = file
                    .expect("internal error: every bag comes from the config")
                    .clone();
                say!(out, "{name} is back to how its file has it");
            }
            Some(Found::Table(name, table)) => {
                let file = original.tables.get(name);
                *table = file
                    .expect("internal error: every table comes from the config")
                    .clone();
                say!(out, "{name} is back to how its file has it");
            }
            Some(Found::Ratchet(label, ratchet)) => {
                let file = match label.player {
                    Some(player) => original
                        .players
                        .get(player)
                        .and_then(|owner| owner.ratchets.get(label.ratchet)),
                    None => original.ratchets.get(label.ratchet),
                };
                *ratchet = file
                    .expect("internal error: every ratchet comes from the config")
                    .clone();
                say!(out, "{label} is back to how its files have it");
            }
            None => return,
        }
        *changed = true;
    }
}

// Borrows the one bag, table or ratchet `name` addresses, telling the user
// on `out` when that is not exactly one of them. A player's own copy is
// addressed as `player/ratchet`. Takes `current` rather than the session, so
// a caller can hold other parts of the session at the same time.
fn resolve<'s>(current: &'s mut Tables, name: &str, out: &mut impl Write) -> Option<Found<'s>> {
    if name.is_empty() {
        say!(out, "which table? `tables` lists them");
        return None;
    }

    let Tables {
        bags,
        tables,
        ratchets,
        players,
        hashes: _,
    } = current;

    // Names come from file stems, which can't hold a `/`.
    if let Some((player, ratchet)) = name.split_once('/') {
        if player == "*" {
            say!(
                out,
                "`*/` names every player's copy, which only `push`, `pull` and `check` take"
            );
            return None;
        }
        let (player, owner) = resolve_in(players, player, "player", out)?;
        let (ratchet, copy) = resolve_in(&mut owner.ratchets, ratchet, "ratchet", out)?;
        let label = Label {
            player: Some(player),
            ratchet,
        };
        return Some(Found::Ratchet(label, copy));
    }

    let bag_matches = name_matches(bags, name);
    let table_matches = name_matches(tables, name);
    let ratchet_matches = name_matches(ratchets, name);

    match (&bag_matches[..], &table_matches[..], &ratchet_matches[..]) {
        ([index], [], []) => {
            let (name, bag) = nth_mut(bags, *index);
            Some(Found::Bag(name, bag))
        }
        ([], [index], []) => {
            let (name, table) = nth_mut(tables, *index);
            Some(Found::Table(name, table))
        }
        ([], [], [index]) => {
            let (ratchet, shared) = nth_mut(ratchets, *index);
            let label = Label {
                player: None,
                ratchet,
            };
            Some(Found::Ratchet(label, shared))
        }
        ([], [], []) => {
            not_found(players, name, out);
            None
        }
        // Several entries share the prefix, across one list or several. The
        // loader refuses duplicate names, so typing more resolves it.
        _ => {
            let matched: Vec<_> = labels(bags, &bag_matches)
                .chain(labels(tables, &table_matches))
                .chain(labels(ratchets, &ratchet_matches))
                .collect();

            say!(out, "{name:?} matches {}", matched.join(", "));
            None
        }
    }
}

// The ratchets `name` addresses: one, or every player's copy for
// `*/ratchet`, each to be rolled for on its own, as each crewmember rolls
// for their own Bends. A bag or table gets a hint instead.
fn resolve_ratchets<'s>(
    current: &'s mut Tables,
    name: &str,
    out: &mut impl Write,
) -> Vec<(Label<'s>, &'s mut Ratchet<Encounter>)> {
    if let Some(ratchet) = name.strip_prefix("*/") {
        return resolve_crew(&mut current.players, ratchet, out);
    }

    match resolve(current, name, out) {
        Some(Found::Ratchet(label, ratchet)) => vec![(label, ratchet)],
        Some(Found::Bag(name, _) | Found::Table(name, _)) => {
            say!(out, "{name} is not a ratchet, `draw {name}` draws from it");
            Vec::new()
        }
        None => Vec::new(),
    }
}

// `*/name`: every player's copy of the one ratchet `name` addresses, matched
// as any name is, exactly or by a prefix only one ratchet has. Players
// without it are left out.
fn resolve_crew<'s>(
    players: &'s mut BTreeMap<String, Player>,
    name: &str,
    out: &mut impl Write,
) -> Vec<(Label<'s>, &'s mut Ratchet<Encounter>)> {
    let matched: BTreeSet<_> = players
        .values()
        .flat_map(|owner| owner.ratchets.keys())
        .map(String::as_str)
        .filter(|ratchet| ratchet.starts_with(name))
        .collect();
    let picked = if matched.contains(name) {
        Some(name)
    } else if matched.len() == 1 {
        matched.first().copied()
    } else {
        None
    };

    // Owned, so the players can be borrowed again to reach their copies.
    let Some(picked) = picked.map(str::to_string) else {
        if matched.is_empty() {
            say!(
                out,
                "no player has a ratchet called {name:?}, `tables` lists them"
            );
        } else {
            let listed: Vec<_> = matched.into_iter().collect();
            say!(out, "{name:?} matches {}", listed.join(", "));
        }
        return Vec::new();
    };

    players
        .iter_mut()
        .filter_map(|(player, owner)| {
            let (ratchet, copy) = owner
                .ratchets
                .iter_mut()
                .find(|(ratchet, _)| ratchet.as_str() == picked)?;
            let label = Label {
                player: Some(player.as_str()),
                ratchet,
            };
            Some((label, copy))
        })
        .collect()
}

// The one entry `name` addresses among the given `entries`, telling the user
// when that is not exactly one. `kind` says what is being looked for.
fn resolve_in<'s, S>(
    entries: &'s mut BTreeMap<String, S>,
    name: &str,
    kind: &str,
    out: &mut impl Write,
) -> Option<(&'s str, &'s mut S)> {
    let matches = name_matches(entries, name);

    match matches[..] {
        [index] => Some(nth_mut(entries, index)),
        [] => {
            say!(out, "no {kind} called {name:?}, `tables` lists them");
            None
        }
        _ => {
            let matched: Vec<_> = labels(entries, &matches).collect();
            say!(out, "{name:?} matches {}", matched.join(", "));
            None
        }
    }
}

// Nothing shared is called `name`, but it may be a ratchet each player has
// their own copy of, which needs the player named.
fn not_found(players: &BTreeMap<String, Player>, name: &str, out: &mut impl Write) {
    let copies: Vec<_> = players
        .iter()
        .flat_map(|(player, owner)| {
            owner
                .ratchets
                .keys()
                .filter(|ratchet| ratchet.starts_with(name))
                .map(move |ratchet| format!("{player}/{ratchet}"))
        })
        .collect();

    if copies.is_empty() {
        say!(out, "no table called {name:?}, `tables` lists them");
    } else {
        say!(
            out,
            "{name:?} is kept per player, name one: {}",
            copies.join(", ")
        );
    }
}

// Indexes, in name order, of the entries `name` addresses. An exact name wins
// outright, so a name that is also the prefix of another stays reachable.
fn name_matches<S>(entries: &BTreeMap<String, S>, name: &str) -> Vec<usize> {
    if let Some(index) = entries.keys().position(|label| label == name) {
        return vec![index];
    }

    entries
        .keys()
        .enumerate()
        .filter_map(|(index, label)| label.starts_with(name).then_some(index))
        .collect()
}

// The entry `name_matches` counted as `index`, with its name borrowed from
// the map for as long as the entry is.
fn nth_mut<S>(entries: &mut BTreeMap<String, S>, index: usize) -> (&str, &mut S) {
    let (name, entry) = entries
        .iter_mut()
        .nth(index)
        .expect("internal error: the index came from these entries");
    (name, entry)
}

// The names `name_matches` gave as the given `indexes`.
fn labels<'s, S>(
    entries: &'s BTreeMap<String, S>,
    indexes: &[usize],
) -> impl Iterator<Item = &'s str> {
    entries
        .keys()
        .enumerate()
        .filter(move |(index, _)| indexes.contains(index))
        .map(|(_, label)| label.as_str())
}

fn draw_from(
    name: &str,
    source: &mut impl Draw<Item = Encounter>,
    count: usize,
    generator: &mut Generator,
    out: &mut impl Write,
) {
    for _ in 0..count {
        match source.draw(generator) {
            Some(item) => say!(out, "{}: {}", name.red(), item.resolve(generator)),
            None => {
                say!(out, "{name} is empty, `refill {name}` to put it all back");
                break;
            }
        }
    }
}

// `"artifacts 3"` splits into `("artifacts", 3)`; anything without a trailing
// number keeps its whole text and draws once.
// Runs the given `entries` again from `current` and `generator`, without
// output, checking that each leaves the session as the log says it did.
// Gives the session as the last of them left it.
pub(crate) fn replay(
    current: Tables,
    generator: Generator,
    original: &Tables,
    entries: &[Entry],
) -> Result<(Tables, Generator), Diverged> {
    let mut session = Session::new(current, original.clone(), generator, io::sink());

    for Entry {
        offset,
        command,
        state,
    } in entries
    {
        session.command(command);
        let replayed = SessionFile::capture(&session.current, &session.generator).state();
        if replayed != *state {
            return Err(Diverged {
                offset: *offset,
                command: command.clone(),
            });
        }
    }

    let Session {
        current,
        original: _,
        generator,
        changed: _,
        out: _,
    } = session;
    Ok((current, generator))
}

// The command word of the given `line`, and the rest of it.
fn words(line: &str) -> (&str, &str) {
    let line = line.trim();
    let (head, rest) = line.split_once(' ').unwrap_or((line, ""));
    (head, rest.trim())
}

// `history`: the segment's commands, each by its offset.
fn history(segment: &Segment, out: &mut impl Write) {
    let entries = &segment.entries;
    let width = entries
        .last()
        .map_or(1, |entry| entry.offset.to_string().len());

    for Entry {
        offset,
        command,
        state: _,
    } in entries
    {
        say!(out, "  {offset:>width$}  {command}");
    }
}

fn split_count(rest: &str) -> (&str, usize) {
    match rest.rsplit_once(' ') {
        Some((name, count)) => match count.parse() {
            Ok(count) => (name.trim(), count),
            Err(_) => (rest, 1),
        },
        None => (rest, 1),
    }
}

// Rolls one ratchet's check and says how it went. Whether a hit was
// recorded, for the caller to know to save.
fn roll_check(
    label: Label<'_>,
    ratchet: &mut Ratchet<Encounter>,
    generator: &mut Generator,
    out: &mut impl Write,
) -> bool {
    let name = label.to_string();
    let level = ratchet.level();

    match ratchet.check(generator) {
        Ok(Outcome::NoCheck) => {
            say!(out, "{name} has no check, its effects follow its level");
            false
        }
        Ok(Outcome::Safe { roll }) => {
            say!(out, "{}: rolled {roll} against {level}, safe", name.red());
            false
        }
        Ok(Outcome::Applied { roll, effect }) => {
            say!(
                out,
                "{}: rolled {roll} against {level}: {}",
                name.red(),
                effect.resolve(generator)
            );
            true
        }
        Ok(Outcome::Exhausted { roll, effect }) => {
            say!(
                out,
                "{}: rolled {roll} against {level}, already used up: {}",
                name.red(),
                effect.resolve(generator)
            );
            true
        }
        Err(error) => {
            say!(out, "{name}: {error}");
            false
        }
    }
}

// Moves one ratchet by `rolled`, a fresh roll of the given `expr` as typed,
// and says how it went. Whether it moved, for the caller to know to save.
fn move_level(
    label: Label<'_>,
    ratchet: &mut Ratchet<Encounter>,
    expr: &str,
    rolled: i64,
    direction: Direction,
    out: &mut impl Write,
) -> bool {
    let Ok(amount) = u32::try_from(rolled) else {
        say!(
            out,
            "{label}: {expr} rolled {rolled}, a level can't move by less than 0"
        );
        return false;
    };

    let Moved { from, to } = match direction {
        Direction::Up => ratchet.push(amount),
        Direction::Down => ratchet.pull(amount),
    };
    say!(
        out,
        "{}: {expr} = {rolled}, level {from} → {to}",
        label.to_string().red()
    );
    true
}

// One line of `tables` for a ratchet, as `  bends       level 7, floor 5`.
fn level_row(name: &str, ratchet: &Ratchet<Encounter>) -> String {
    format!("  {name:<12}{}", level_text(ratchet))
}

// A ratchet's level, with its floor when it has one: `level 7, floor 5`.
fn level_text(ratchet: &Ratchet<Encounter>) -> String {
    match ratchet.floor {
        0 => format!("level {}", ratchet.level()),
        floor => format!("level {}, floor {floor}", ratchet.level()),
    }
}

// The body of `effects`, one effect a line. Dice are written out, not rolled:
// a fresh roll would print a number the table never saw.
fn print_effects(ratchet: &Ratchet<Encounter>, out: &mut impl Write) {
    match ratchet.effects() {
        Effects::Hits(rows) if rows.is_empty() => say!(out, "  nothing has come up yet"),
        Effects::Hits(rows) => {
            for RowHits {
                effect,
                hits,
                applied,
            } in rows
            {
                let used_up = if hits > applied {
                    format!(" (came up {hits} times, used up)")
                } else {
                    String::new()
                };
                say!(out, "  {applied}×  {}{used_up}", effect.unrolled());
            }
        }
        Effects::Steps(steps) if steps.is_empty() => say!(out, "  nothing in force at this level"),
        Effects::Steps(steps) => {
            for effect in steps {
                say!(out, "  {}", effect.unrolled());
            }
        }
    }
}

// One line of `tables`, as `  artifacts    100 left  unique`.
fn row(name: &str, source: &impl Draw) -> String {
    let measure = if source.exhausts() { "left" } else { "rows" };
    let unique = if source.unique() { "  unique" } else { "" };

    format!("  {name:<12}{:>4} {measure}{unique}", source.remaining())
}

fn refill_one(name: &str, source: &mut impl Draw, out: &mut impl Write) {
    source.fill();

    if source.exhausts() {
        say!(out, "{name} refilled, {} available", source.remaining());
    } else {
        say!(out, "{name} rolls fresh every time, nothing to put back");
    }
}

fn roll(expr: &str, generator: &mut Generator, out: &mut impl Write) {
    match DiceExpr::parse(expr) {
        Some(dice) => say!(out, "{expr} = {}", dice.eval(generator)),
        None => say!(out, "{expr:?} is not a dice expression, try `roll 2d6+3`"),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::num::NonZeroU32;

    use rand::SeedableRng;

    use super::*;
    use crate::modules::persistence::Reason;
    use crate::modules::ratchets::{Check, CheckRow, Payoff, Trigger, Uses};

    fn bag() -> Bag<Encounter> {
        Bag::try_new(
            HashMap::from([(Encounter::markup("relic"), 1.0)]),
            None,
            false,
        )
        .unwrap()
    }

    fn table(unique: bool) -> Table<Encounter> {
        Table::try_new(
            HashMap::from([(1..=10, (Encounter::markup("a diver"), false))]),
            unique,
        )
        .unwrap()
    }

    // A ratchet at the given `level` whose check always rolls 3 and hits
    // when that is at or over the level, so at 0 every check hits. Its one
    // row applies once.
    fn ratchet(level: u32) -> Ratchet<Encounter> {
        let row = CheckRow {
            effect: Encounter::markup("gain Paranoid"),
            uses: Uses::Limited(NonZeroU32::MIN),
        };
        let rows = Table::try_new(HashMap::from([(1..=10, (row, false))]), false).unwrap();
        let check = Check::try_new("3".to_string(), Trigger::AtOrOver, rows).unwrap();
        Ratchet::try_new(level, 0, Payoff::Check(check)).unwrap()
    }

    // A ratchet at the given `level` whose check rolls `die` and hits at or
    // over the level.
    fn ratchet_rolling(die: &str, level: u32) -> Ratchet<Encounter> {
        let row = CheckRow {
            effect: Encounter::markup("gain Paranoid"),
            uses: Uses::Unlimited,
        };
        let rows = Table::try_new(HashMap::from([(0..=100, (row, false))]), false).unwrap();
        let check = Check::try_new(die.to_string(), Trigger::AtOrOver, rows).unwrap();
        Ratchet::try_new(level, 0, Payoff::Check(check)).unwrap()
    }

    // A player with their own copy of a ratchet called "fear".
    fn player() -> Player {
        Player {
            ratchets: BTreeMap::from([("fear".to_string(), ratchet(0))]),
        }
    }

    // Output goes nowhere: these check what a command did, not what it said.
    type Quiet = Session<io::Sink>;

    // A session straight from its files: what it starts with is the original.
    fn fresh(current: Tables) -> Quiet {
        quiet(current.clone(), current)
    }

    // Any seed will do: these check what a command did, not what it drew.
    fn quiet(current: Tables, original: Tables) -> Quiet {
        Session::new(current, original, Generator::seed_from_u64(0), io::sink())
    }

    // One bag, two tables, a shared ratchet, and two players with their own
    // copies of another.
    fn session() -> Quiet {
        fresh(Tables {
            bags: BTreeMap::from([("artifacts".to_string(), bag())]),
            tables: BTreeMap::from([
                ("encounters".to_string(), table(false)),
                ("rumours".to_string(), table(true)),
            ]),
            ratchets: BTreeMap::from([("bends".to_string(), ratchet(0))]),
            players: BTreeMap::from([
                ("alice".to_string(), player()),
                ("bob".to_string(), player()),
            ]),
            hashes: BTreeMap::new(),
        })
    }

    // The session's ratchet called `name`, as `bends` or `alice/fear`.
    fn ratchet_named<'s>(session: &'s Quiet, name: &str) -> &'s Ratchet<Encounter> {
        match name.split_once('/') {
            Some((player, ratchet)) => &session.current.players[player].ratchets[ratchet],
            None => &session.current.ratchets[name],
        }
    }

    fn level(session: &Quiet, name: &str) -> u32 {
        ratchet_named(session, name).level()
    }

    fn hits(session: &Quiet, name: &str) -> BTreeMap<u32, u32> {
        ratchet_named(session, name).triggered_effects_count.clone()
    }

    // How many are left in the bag or table called `name`.
    fn left(session: &Quiet, name: &str) -> usize {
        let bag = session.current.bags.get(name);
        let table = session.current.tables.get(name);

        match (bag, table) {
            (Some(bag), None) => bag.remaining(),
            (None, Some(table)) => table.remaining(),
            _ => panic!("no single entry called {name:?}"),
        }
    }

    fn resolved(session: &mut Quiet, name: &str) -> Option<String> {
        match resolve(&mut session.current, name, &mut session.out)? {
            Found::Bag(name, _) | Found::Table(name, _) => Some(name.to_string()),
            Found::Ratchet(label, _) => Some(label.to_string()),
        }
    }

    #[test]
    fn names_resolve_across_every_list() {
        let mut session = session();

        assert_eq!(
            resolved(&mut session, "artifacts").as_deref(),
            Some("artifacts")
        );
        assert_eq!(
            resolved(&mut session, "encounters").as_deref(),
            Some("encounters")
        );
        assert_eq!(
            resolved(&mut session, "rumours").as_deref(),
            Some("rumours")
        );
        assert_eq!(resolved(&mut session, "bends").as_deref(), Some("bends"));
        assert_eq!(resolved(&mut session, "nope"), None);
    }

    #[test]
    fn prefixes_resolve_when_they_match_one_entry() {
        let mut session = session();

        assert_eq!(resolved(&mut session, "art").as_deref(), Some("artifacts"));
        assert_eq!(resolved(&mut session, "enc").as_deref(), Some("encounters"));
        assert_eq!(resolved(&mut session, "r").as_deref(), Some("rumours"));
    }

    #[test]
    fn an_exact_name_wins_over_a_longer_one() {
        let mut session = fresh(Tables {
            bags: BTreeMap::from([("art".to_string(), bag()), ("artifacts".to_string(), bag())]),
            ..Tables::default()
        });

        assert_eq!(resolved(&mut session, "art").as_deref(), Some("art"));
        assert_eq!(
            resolved(&mut session, "artif").as_deref(),
            Some("artifacts")
        );
    }

    #[test]
    fn a_prefix_matching_a_bag_and_a_table_resolves_to_neither() {
        let mut session = fresh(Tables {
            bags: BTreeMap::from([("relics".to_string(), bag())]),
            tables: BTreeMap::from([("rumours".to_string(), table(false))]),
            ..Tables::default()
        });

        assert_eq!(resolved(&mut session, "r"), None);
    }

    #[test]
    fn a_table_past_the_end_of_the_bags_is_safe() {
        let mut session = session();

        session.command("draw rumours");
        assert_eq!(left(&session, "rumours"), 0, "a unique row is consumed");

        session.command("refill rumours");
        assert_eq!(left(&session, "rumours"), 1);
    }

    #[test]
    fn drawing_from_a_table_leaves_the_bags_alone() {
        let mut session = session();

        session.command("draw encounters 3");

        assert_eq!(left(&session, "artifacts"), 1);
    }

    #[test]
    fn refill_with_no_name_covers_both_kinds() {
        let mut session = session();
        session.command("draw artifacts");
        session.command("draw rumours");
        assert_eq!(left(&session, "artifacts"), 0);
        assert_eq!(left(&session, "rumours"), 0);

        session.command("refill");

        assert_eq!(left(&session, "artifacts"), 1);
        assert_eq!(left(&session, "rumours"), 1);
    }

    #[test]
    fn split_count_only_takes_a_trailing_number() {
        assert_eq!(split_count("artifacts 3"), ("artifacts", 3));
        assert_eq!(split_count("artifacts"), ("artifacts", 1));
        assert_eq!(
            split_count("the reactor is failing"),
            ("the reactor is failing", 1)
        );
    }

    #[test]
    fn a_row_counts_down_only_when_drawing_exhausts() {
        let session = session();
        let Tables { bags, tables, .. } = &session.current;

        assert!(row("artifacts", &bags["artifacts"]).contains("1 left"));
        assert!(row("encounters", &tables["encounters"]).contains("1 rows"));
        assert!(row("rumours", &tables["rumours"]).contains("1 left  unique"));
    }

    fn saves(session: &mut Quiet, line: &str) -> usize {
        let mut log = log(session);
        let mut count = 0;
        session.step(line, &mut log, &mut |_: Record<'_>, _: &SessionFile| {
            count += 1;
        });
        count
    }

    // A log beginning where the given `session` is now.
    fn log(session: &Quiet) -> Log {
        let start = SessionFile::capture(&session.current, &session.generator);
        Log::unwritten(Segment::new(1, Reason::New, start))
    }

    #[test]
    fn drawing_and_refilling_save() {
        let mut session = session();

        assert_eq!(saves(&mut session, "draw artifacts"), 1);
        assert_eq!(saves(&mut session, "refill artifacts"), 1);
        assert_eq!(saves(&mut session, "refill"), 1);
    }

    #[test]
    fn looking_does_not_save() {
        let mut session = session();

        for line in [
            "tables",
            "help",
            "effects bends",
            "render *x*",
            "roll lots",
            "",
            "draw nothing-by-that-name",
        ] {
            assert_eq!(saves(&mut session, line), 0, "{line:?}");
        }
    }

    #[test]
    fn rolling_dice_saves() {
        let mut session = session();

        for line in ["roll 2d6", "render [1d6] rats", "push bends 1d10"] {
            assert_eq!(saves(&mut session, line), 1, "{line:?}");
        }
    }

    #[test]
    fn a_check_that_misses_on_dice_still_saves() {
        // A d4 never reaches level 5, so this check always misses.
        let mut session = fresh(Tables {
            ratchets: BTreeMap::from([("bends".to_string(), ratchet_rolling("1d4", 5))]),
            ..Tables::default()
        });

        assert_eq!(saves(&mut session, "check bends"), 1);
        assert!(hits(&session, "bends").is_empty());
    }

    // The session after `lines`, from a fresh one seeded with `seed`, as saved.
    fn after(seed: u64, lines: &[&str]) -> String {
        let current = session().current;
        let mut session = Session::new(
            current.clone(),
            current,
            Generator::seed_from_u64(seed),
            io::sink(),
        );
        let mut log = log(&session);
        for line in lines {
            session.step(line, &mut log, &mut |_: Record<'_>, _: &SessionFile| ());
        }
        let saved = SessionFile::capture(&session.current, &session.generator);
        serde_json::to_string(&saved).unwrap()
    }

    #[test]
    fn the_same_seed_and_commands_end_in_the_same_session() {
        let lines = [
            "draw encounters 3",
            "draw artifacts",
            "push */fear 1d10",
            "roll 3d6",
            "draw rumours",
        ];

        assert_eq!(after(7, &lines), after(7, &lines));
        assert_ne!(after(7, &lines), after(8, &lines));
    }

    // A seeded session that keeps what it says, and a log beginning where
    // it is.
    fn heard() -> (Session<Vec<u8>>, Log) {
        let current = session().current;
        let generator = Generator::seed_from_u64(7);
        let session = Session::new(current.clone(), current, generator, Vec::new());
        let start = SessionFile::capture(&session.current, &session.generator);
        let log = Log::unwritten(Segment::new(1, Reason::New, start));
        (session, log)
    }

    // The fingerprint of the given `session` as it stands.
    fn state<W>(session: &Session<W>) -> String {
        SessionFile::capture(&session.current, &session.generator).state()
    }

    // Runs the given `line`, and gives how many saves it made and what it
    // said.
    fn hear(session: &mut Session<Vec<u8>>, log: &mut Log, line: &str) -> (usize, String) {
        let mut saves = 0;
        session.step(line, log, &mut |_: Record<'_>, _: &SessionFile| {
            saves += 1;
        });
        let said = String::from_utf8(std::mem::take(&mut session.out)).unwrap();
        (saves, said)
    }

    const PLAYED: [&str; 4] = [
        "draw artifacts",
        "roll 2d6",
        "push bends 1d10",
        "draw rumours",
    ];

    // Plays `PLAYED`, and gives the state at the start and after each.
    fn played(session: &mut Session<Vec<u8>>, log: &mut Log) -> Vec<String> {
        let start = state(session);
        let after = PLAYED.iter().map(|line| {
            hear(session, log, line);
            state(session)
        });
        std::iter::once(start).chain(after).collect()
    }

    #[test]
    fn rewinding_goes_back_to_just_after_the_offset_in_a_new_segment() {
        let (mut session, mut log) = heard();
        let states = played(&mut session, &mut log);

        let (saves, said) = hear(&mut session, &mut log, "rewind 2");

        assert_eq!(said, "rewound to 2 (roll 2d6)\n");
        assert_eq!(saves, 1);
        assert_eq!(state(&session), states[2]);
        let Segment { header, entries } = log.segment();
        assert_eq!((header.segment, header.reason), (2, Reason::Rewind));
        let commands: Vec<_> = entries.iter().map(|entry| entry.command.as_str()).collect();
        assert_eq!(commands, PLAYED[..2]);
    }

    #[test]
    fn after_a_rewind_the_same_commands_play_out_the_same_again() {
        let (mut session, mut log) = heard();
        let states = played(&mut session, &mut log);

        hear(&mut session, &mut log, "rewind 1");
        let again: Vec<_> = PLAYED[1..]
            .iter()
            .map(|line| {
                hear(&mut session, &mut log, line);
                state(&session)
            })
            .collect();

        assert_eq!(again, states[2..]);
    }

    #[test]
    fn rewinding_to_0_goes_back_to_the_start() {
        let (mut session, mut log) = heard();
        let states = played(&mut session, &mut log);

        let (_, said) = hear(&mut session, &mut log, "rewind 0");

        assert_eq!(said, "rewound to 0 (the start)\n");
        assert_eq!(state(&session), states[0]);
        assert!(log.segment().entries.is_empty());
    }

    #[test]
    fn rewinding_past_the_end_changes_nothing() {
        let (mut session, mut log) = heard();
        played(&mut session, &mut log);
        let before = state(&session);

        let no_offset = "cannot rewind: give an offset from `history`, or 0 for the start";
        for (line, error) in [
            ("rewind 9", "cannot rewind to 9: the log ends at 4"),
            ("rewind", no_offset),
            ("rewind -1", no_offset),
        ] {
            let (saves, said) = hear(&mut session, &mut log, line);

            assert_eq!(said, format!("{error}\n"));
            assert_eq!(saves, 0, "{line}");
        }
        assert_eq!(state(&session), before);
        assert_eq!(log.segment().header.segment, 1);
    }

    #[test]
    fn rewinding_through_a_log_that_does_not_replay_changes_nothing() {
        let (mut session, mut log) = heard();
        played(&mut session, &mut log);
        let before = state(&session);
        let mut tampered = log.segment().clone();
        tampered.entries[1].state = "0".repeat(16);
        let mut log = Log::written(tampered);

        let (saves, said) = hear(&mut session, &mut log, "rewind 3");

        assert_eq!(
            said,
            "cannot rewind: replay differs from the log at 2 (roll 2d6)\n"
        );
        assert_eq!(saves, 0);
        assert_eq!(state(&session), before);
    }

    #[test]
    fn history_and_rewind_are_not_recorded() {
        let (mut session, mut log) = heard();
        played(&mut session, &mut log);

        hear(&mut session, &mut log, "history");
        hear(&mut session, &mut log, "rewind 4");
        let (_, said) = hear(&mut session, &mut log, "history");

        let listed: Vec<_> = said.lines().map(str::trim).collect();
        assert_eq!(
            listed,
            [
                "1  draw artifacts",
                "2  roll 2d6",
                "3  push bends 1d10",
                "4  draw rumours"
            ]
        );
    }

    #[test]
    fn resetting_saves() {
        let mut session = session();

        assert_eq!(saves(&mut session, "reset art"), 1);
        assert_eq!(saves(&mut session, "reset"), 1);
        assert_eq!(saves(&mut session, "reset nothing-by-that-name"), 0);
    }

    // A bag whose file starts it part-drawn: 3 of 4 left.
    fn part_drawn() -> Bag<Encounter> {
        Bag::try_new(
            HashMap::from([
                (Encounter::markup("common"), 0.75),
                (Encounter::markup("rare"), 0.25),
            ]),
            Some(HashMap::from([
                (Encounter::markup("common"), 2),
                (Encounter::markup("rare"), 1),
            ])),
            false,
        )
        .unwrap()
    }

    #[test]
    fn reset_goes_back_to_the_file_where_refill_fills_up() {
        let mut session = fresh(Tables {
            bags: BTreeMap::from([("loot".to_string(), part_drawn())]),
            ..Tables::default()
        });
        session.command("draw loot 3");
        assert_eq!(left(&session, "loot"), 0);

        session.command("refill loot");
        assert_eq!(left(&session, "loot"), 4);

        session.command("reset lo");
        assert_eq!(left(&session, "loot"), 3);
    }

    #[test]
    fn reset_with_no_name_undoes_a_restored_session() {
        // Restored from a save with the bag emptied, over a file that has it
        // part-drawn.
        let emptied = {
            let mut emptied = part_drawn();
            while emptied.draw(&mut Generator::seed_from_u64(0)).is_some() {}
            emptied
        };
        let original = Tables {
            bags: BTreeMap::from([("loot".to_string(), part_drawn())]),
            tables: BTreeMap::from([("rumours".to_string(), table(true))]),
            ratchets: BTreeMap::from([("bends".to_string(), ratchet(0))]),
            players: BTreeMap::from([("alice".to_string(), player())]),
            hashes: BTreeMap::new(),
        };
        let used = {
            let mut used = table(true);
            used.draw(&mut Generator::seed_from_u64(0));
            used
        };
        // And the ratchets checked once, so they have a hit recorded.
        let checked = {
            let mut checked = ratchet(0);
            checked.check(&mut Generator::seed_from_u64(0)).unwrap();
            checked
        };
        let alice = Player {
            ratchets: BTreeMap::from([("fear".to_string(), checked.clone())]),
        };
        let current = Tables {
            bags: BTreeMap::from([("loot".to_string(), emptied)]),
            tables: BTreeMap::from([("rumours".to_string(), used)]),
            ratchets: BTreeMap::from([("bends".to_string(), checked)]),
            players: BTreeMap::from([("alice".to_string(), alice)]),
            hashes: BTreeMap::new(),
        };
        let mut session = quiet(current, original);

        session.command("reset");

        assert_eq!(left(&session, "loot"), 3);
        assert_eq!(left(&session, "rumours"), 1);
        assert!(hits(&session, "bends").is_empty());
        assert!(hits(&session, "alice/fear").is_empty());
    }

    // -- ratchets -------------------------------------------------------------

    #[test]
    fn a_check_that_hits_is_recorded_and_saves() {
        let mut session = session();

        assert_eq!(saves(&mut session, "check bends"), 1);
        assert_eq!(hits(&session, "bends"), BTreeMap::from([(1, 1)]));
    }

    #[test]
    fn a_hit_on_a_used_up_row_is_still_recorded() {
        let mut session = session();
        session.command("check bends");

        assert_eq!(saves(&mut session, "check bends"), 1);
        assert_eq!(hits(&session, "bends"), BTreeMap::from([(1, 2)]));
    }

    #[test]
    fn a_check_that_misses_without_dice_saves_nothing() {
        // 3 is under level 5, and this check only hits at or over it. Its die
        // is the constant 3, so nothing is rolled either.
        let mut session = fresh(Tables {
            ratchets: BTreeMap::from([("bends".to_string(), ratchet(5))]),
            ..Tables::default()
        });

        assert_eq!(saves(&mut session, "check bends"), 0);
        assert!(hits(&session, "bends").is_empty());
    }

    #[test]
    fn checking_a_table_or_drawing_from_a_ratchet_saves_nothing() {
        let mut session = session();

        for line in ["check rumours", "check artifacts", "draw bends", "check"] {
            assert_eq!(saves(&mut session, line), 0, "{line:?}");
        }
        assert!(hits(&session, "bends").is_empty());
    }

    #[test]
    fn pushing_a_ratchet_raises_its_level_and_saves() {
        let mut session = session();

        assert_eq!(saves(&mut session, "push bends 3"), 1);
        assert_eq!(level(&session, "bends"), 3);
    }

    #[test]
    fn pulling_a_ratchet_stops_at_zero() {
        let mut session = fresh(Tables {
            ratchets: BTreeMap::from([("bends".to_string(), ratchet(2))]),
            ..Tables::default()
        });

        assert_eq!(saves(&mut session, "pull bends 5"), 1);
        assert_eq!(level(&session, "bends"), 0);
    }

    #[test]
    fn a_dice_amount_moves_by_what_it_rolls() {
        let mut session = session();

        session.command("push bends 1d10");

        let level = level(&session, "bends");
        assert!((1..=10).contains(&level), "{level}");
    }

    #[test]
    fn a_push_that_cannot_be_done_moves_nothing_and_saves_nothing() {
        let mut session = session();

        // No amount, an amount that is not dice, a name that is not a
        // ratchet, and no name at all.
        for line in ["push bends", "push bends lots", "push rumours 3", "push 3"] {
            assert_eq!(saves(&mut session, line), 0, "{line:?}");
        }
        assert_eq!(level(&session, "bends"), 0);
    }

    #[test]
    fn a_push_that_rolls_below_zero_moves_nothing_but_saves_the_roll() {
        let mut session = session();

        assert_eq!(saves(&mut session, "push bends 1d5-10"), 1);
        assert_eq!(level(&session, "bends"), 0);
    }

    #[test]
    fn refilling_a_ratchet_by_name_clears_its_hits() {
        let mut session = session();
        session.command("check bends");

        assert_eq!(saves(&mut session, "refill bends"), 1);
        assert!(hits(&session, "bends").is_empty());
    }

    #[test]
    fn a_bare_refill_leaves_ratchets_alone() {
        let mut session = session();
        session.command("check bends");
        session.command("check alice/fear");

        session.command("refill");

        assert_eq!(hits(&session, "bends"), BTreeMap::from([(1, 1)]));
        assert_eq!(hits(&session, "alice/fear"), BTreeMap::from([(1, 1)]));
    }

    #[test]
    fn listing_effects_saves_nothing() {
        let mut session = session();
        saves(&mut session, "check bends");

        for line in [
            "effects bends",
            "effects alice/fear",
            "effects rumours",
            "effects",
        ] {
            assert_eq!(saves(&mut session, line), 0, "{line:?}");
        }
    }

    #[test]
    fn resetting_a_ratchet_by_name_goes_back_to_its_file() {
        let mut session = session();
        session.command("check bends");

        assert_eq!(saves(&mut session, "reset bends"), 1);
        assert!(hits(&session, "bends").is_empty());
    }

    // -- players --------------------------------------------------------------

    #[test]
    fn a_players_copy_resolves_by_player_and_ratchet() {
        let mut session = session();

        assert_eq!(
            resolved(&mut session, "alice/fear").as_deref(),
            Some("alice/fear")
        );
        assert_eq!(resolved(&mut session, "b/f").as_deref(), Some("bob/fear"));
        assert_eq!(resolved(&mut session, "carol/fear"), None);
        assert_eq!(resolved(&mut session, "alice/bends"), None);
    }

    #[test]
    fn a_ratchet_kept_per_player_needs_the_player_named() {
        let mut session = session();

        assert_eq!(resolved(&mut session, "fear"), None);
        assert_eq!(saves(&mut session, "check fear"), 0);
    }

    #[test]
    fn checking_one_players_copy_leaves_the_others_alone() {
        let mut session = session();

        assert_eq!(saves(&mut session, "check alice/fear"), 1);

        assert_eq!(hits(&session, "alice/fear"), BTreeMap::from([(1, 1)]));
        assert!(hits(&session, "bob/fear").is_empty());
    }

    #[test]
    fn pushing_and_pulling_move_one_players_copy() {
        let mut session = session();

        assert_eq!(saves(&mut session, "push bob/fear 7"), 1);
        assert_eq!(saves(&mut session, "pull bob/fear 2"), 1);

        assert_eq!(level(&session, "bob/fear"), 5);
        assert_eq!(level(&session, "alice/fear"), 0);
    }

    #[test]
    fn pushing_every_players_copy_moves_each_one() {
        let mut session = session();

        assert_eq!(saves(&mut session, "push */fear 3"), 1);

        assert_eq!(level(&session, "alice/fear"), 3);
        assert_eq!(level(&session, "bob/fear"), 3);
    }

    #[test]
    fn each_players_copy_gets_a_roll_of_its_own() {
        let mut session = session();

        // Two rolls of 1d1000000 agree once in a million.
        session.command("push */fear 1d1000000");

        assert_ne!(level(&session, "alice/fear"), level(&session, "bob/fear"));
    }

    #[test]
    fn pulling_every_players_copy_stops_each_at_its_floor() {
        let mut session = session();
        session.command("push alice/fear 4");

        assert_eq!(saves(&mut session, "pull */f 9"), 1);

        assert_eq!(level(&session, "alice/fear"), 0);
        assert_eq!(level(&session, "bob/fear"), 0);
    }

    #[test]
    fn a_player_without_the_ratchet_is_left_out() {
        let mut session = fresh(Tables {
            players: BTreeMap::from([
                ("alice".to_string(), player()),
                ("carol".to_string(), Player::default()),
            ]),
            ..Tables::default()
        });

        assert_eq!(saves(&mut session, "push */fear 2"), 1);

        assert_eq!(level(&session, "alice/fear"), 2);
        assert!(session.current.players["carol"].ratchets.is_empty());
    }

    #[test]
    fn a_crew_push_that_names_no_one_ratchet_saves_nothing() {
        let fearful = Player {
            ratchets: BTreeMap::from([
                ("fear".to_string(), ratchet(0)),
                ("fever".to_string(), ratchet(0)),
            ]),
        };
        let mut session = fresh(Tables {
            players: BTreeMap::from([("alice".to_string(), fearful)]),
            ..Tables::default()
        });

        // No such ratchet, and two that share the prefix.
        for line in ["push */nope 3", "push */fe 3"] {
            assert_eq!(saves(&mut session, line), 0, "{line:?}");
        }
        // A roll below 0 moves nothing, but the dice were rolled.
        assert_eq!(saves(&mut session, "push */fear 1d5-10"), 1);
        assert_eq!(level(&session, "alice/fear"), 0);
    }

    #[test]
    fn checking_every_players_copy_records_each_hit() {
        let mut session = session();

        assert_eq!(saves(&mut session, "check */fear"), 1);

        assert_eq!(hits(&session, "alice/fear"), BTreeMap::from([(1, 1)]));
        assert_eq!(hits(&session, "bob/fear"), BTreeMap::from([(1, 1)]));
    }

    #[test]
    fn a_crew_check_that_misses_everyone_without_dice_saves_nothing() {
        // Every check rolls the constant 3, under these level 5 copies.
        let steady = Player {
            ratchets: BTreeMap::from([("fear".to_string(), ratchet(5))]),
        };
        let mut session = fresh(Tables {
            players: BTreeMap::from([
                ("alice".to_string(), steady.clone()),
                ("bob".to_string(), steady),
            ]),
            ..Tables::default()
        });

        assert_eq!(saves(&mut session, "check */fear"), 0);
        assert!(hits(&session, "alice/fear").is_empty());
    }

    #[test]
    fn only_push_pull_and_check_take_every_player() {
        let mut session = session();
        saves(&mut session, "check alice/fear");

        for line in ["effects */fear", "refill */fear", "reset */fear"] {
            assert_eq!(saves(&mut session, line), 0, "{line:?}");
        }
        assert_eq!(hits(&session, "alice/fear"), BTreeMap::from([(1, 1)]));
    }

    #[test]
    fn resetting_a_players_copy_goes_back_to_its_files() {
        let mut session = session();
        session.command("push alice/fear 4");
        session.command("push bob/fear 4");

        assert_eq!(saves(&mut session, "reset alice/fear"), 1);

        assert_eq!(level(&session, "alice/fear"), 0);
        assert_eq!(level(&session, "bob/fear"), 4);
    }
}
