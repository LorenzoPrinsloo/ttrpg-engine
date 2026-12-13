mod ratchet;

pub use ratchet::{Ratchet, RatchetError, Trigger};

pub(crate) use ratchet::{Check, CheckRow, Effects, Outcome, Payoff, RowHits, Thresholds, Uses};
