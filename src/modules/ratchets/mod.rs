mod ratchet;

pub use self::ratchet::{Ratchet, RatchetError, Trigger};

pub(crate) use self::ratchet::{
    Check, CheckRow, Effects, Outcome, Payoff, RowHits, Thresholds, Uses,
};
