use rand::{Rng, RngExt};

pub trait Dice {
    fn d(self, sides: &u32, rng: &mut impl Rng) -> u32;
}

impl Dice for u32 {
    fn d(self, sides: &u32, rng: &mut impl Rng) -> u32 {
        (0..self).map(|_| rng.random_range(1..=*sides)).sum()
    }
}
