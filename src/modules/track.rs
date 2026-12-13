// A score that moves up and down, kept apart from `Draw` because nothing is
// picked at random from it: `remaining`, `unique` and `exhausts` mean nothing
// here.
//
// Implemented by `Ratchet`. A pressure vessel (TODO.md) would be the next.
pub(crate) trait Track {
    fn level(&self) -> u32;

    fn push(&mut self, amount: u32) -> Moved;

    // Stops at the track's floor, which is 0 unless it sets one.
    fn pull(&mut self, amount: u32) -> Moved;

    // Back to the floor.
    fn clear(&mut self);
}

// Where a push or pull took a track, so the caller can tell what it passed.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(crate) struct Moved {
    pub(crate) from: u32,
    pub(crate) to: u32,
}
