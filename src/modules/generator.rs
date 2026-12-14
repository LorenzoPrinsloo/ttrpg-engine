// The random number generator a session takes every random choice from: a
// marble, a row, each die. One per session, handed down as `&mut impl Rng`,
// so the same seed gives the same results.
//
// Named after its algorithm, xoshiro256++, rather than rand's `StdRng` or
// `SmallRng`: rand may swap either for another algorithm in any release, and
// a saved generator has to give the same numbers after `cargo update`.
pub(crate) type Generator = rand::rngs::Xoshiro256PlusPlus;
