//! Budget tracker core: every peso of math lives here (PLAN §12.1).
//!
//! The frontend never does money math. It receives formatted strings and
//! plain numbers for drawing, produced by this crate. No Tauri dependency,
//! so everything is unit-tested on the desktop.

pub mod allocation;
pub mod budget;
pub mod calendar;
pub mod capture;
pub mod cards;
pub mod ladder;
pub mod loans;
pub mod money;
pub mod moto;
pub mod pace;
pub mod payday;
pub mod purchases;
pub mod receipt;
pub mod share;
pub mod fuel;
pub mod payoff;
pub mod speech;
pub mod statement;
pub mod status;
pub mod time;

pub use money::Centavos;
