use std::cmp::Ordering;

use rand::Rng;

use crate::markup;
use crate::markup::{Node, parse};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Data {
    Markup(Vec<Node>),
}

// No `Display`: showing an encounter rolls its dice, so it takes the
// session's generator, through `resolve`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Encounter {
    pub data: Data,
    pub(crate) raw_text: String,
}

impl Encounter {
    pub fn markup(expr: &str) -> Self {
        Self {
            data: Data::Markup(parse(expr)),
            raw_text: expr.to_string(),
        }
    }

    // Its text, with each `[...]` rolled with the given `rng`.
    pub fn resolve(&self, rng: &mut impl Rng) -> String {
        match &self.data {
            Data::Markup(nodes) => markup::render_nodes(nodes, rng),
        }
    }

    // Styled like `resolve`, but with its dice written out instead of rolled.
    pub(crate) fn unrolled(&self) -> String {
        match &self.data {
            Data::Markup(nodes) => markup::render_nodes_unrolled(nodes),
        }
    }
}

// Ordered by text, so a bag keeps its marbles in the same order in every run
// and a seeded draw picks the same one. The text is all an encounter is:
// `data` is parsed from it.
impl Ord for Encounter {
    fn cmp(&self, other: &Self) -> Ordering {
        // ast-grep-ignore: destructure-exhaustively
        self.raw_text.cmp(&other.raw_text)
    }
}

impl PartialOrd for Encounter {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
