use std::fmt::{self, Display};

use rand::Rng;

use crate::encounters::Dice;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub struct Die {
    pub n: u32,
    pub sides: u32,
}

impl Die {
    pub fn roll(&self, rng: &mut impl Rng) -> u32 {
        self.n.d(&self.sides, rng)
    }
}

// As it is written: `2d6`.
impl Display for Die {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { n, sides } = self;
        write!(f, "{n}d{sides}")
    }
}
