use std::convert::Infallible;

use rand::rngs::Xoshiro256PlusPlus;
use rand::{SeedableRng, TryRng};
use serde::{Deserialize, Serialize};

// The random number generator a session takes every random choice from: a
// marble, a row, each die. One per session, handed down as `&mut impl Rng`,
// so the same seed gives the same results. It keeps the seed it began from,
// for the player to start the same game again with `--seed`.
//
// Built on xoshiro256++ by name, rather than rand's `StdRng` or `SmallRng`:
// rand may swap either for another algorithm in any release, and a saved
// generator has to give the same numbers after `cargo update`.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub(crate) struct Generator {
    seed: u64,
    rng: Xoshiro256PlusPlus,
}

impl Generator {
    pub(crate) fn seed(&self) -> u64 {
        self.seed
    }
}

// A seed is the `u64` a player types after `--seed`. With it as the whole
// seed, `rand::make_rng` picks one a player can type back in, rather than
// state no seed leads to.
impl SeedableRng for Generator {
    type Seed = [u8; 8];

    fn from_seed(seed: Self::Seed) -> Self {
        Self::seed_from_u64(u64::from_le_bytes(seed))
    }

    fn seed_from_u64(seed: u64) -> Self {
        let rng = Xoshiro256PlusPlus::seed_from_u64(seed);
        Self { seed, rng }
    }
}

// Every number comes from xoshiro; the seed only rides along.
impl TryRng for Generator {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        self.rng.try_next_u32()
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        self.rng.try_next_u64()
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Self::Error> {
        self.rng.try_fill_bytes(dst)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use rand::{Rng, RngExt};

    use super::*;

    #[test]
    fn a_random_generator_is_played_again_by_its_seed() {
        let random: Generator = rand::make_rng();
        let again = Generator::seed_from_u64(random.seed());
        assert_eq!(again, random);
    }

    #[test]
    fn a_seed_gives_the_numbers_xoshiro_gives_for_it() {
        let mut generator = Generator::seed_from_u64(42);
        let mut xoshiro = Xoshiro256PlusPlus::seed_from_u64(42);
        let ours: Vec<_> = (0..4).map(|_| generator.next_u64()).collect();
        let theirs: Vec<_> = (0..4).map(|_| xoshiro.next_u64()).collect();
        assert_eq!(ours, theirs);
    }

    #[test]
    fn drawing_moves_the_generator_but_not_its_seed() {
        let mut generator = Generator::seed_from_u64(7);
        let start = generator.clone();
        generator.random_range(1..=6);
        assert_ne!(generator, start);
        assert_eq!(generator.seed(), 7);
    }
}
