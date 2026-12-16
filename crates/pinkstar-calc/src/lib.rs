// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Calculator core of the PinkStarOS desktop, without any user interface.
//!
//! - [`Calculator`]: evaluates typed expressions, keeps `ans`, memory
//!   (M+, M−, MR, MC, MS) and the history, and formats results.
//! - [`Keypad`]: the key-by-key state machine of a pocket calculator,
//!   built on the same evaluator.
//! - Numbers ([`Number`]) are exact fractions of big integers for the basic
//!   operations, so `0.1 + 0.2 = 0.3` exactly; floating point is used only
//!   for transcendental functions and irrational roots, and the display
//!   rounds those to 15 significant digits.
//! - Programmer mode ([`IntMode`]): word widths of 8 to 64 bits, signed or
//!   unsigned, bases 2, 8, 10 and 16, bit operations.
//!
//! Syntax, precedence and the percent rule are documented in [`parser`]
//! and [`eval`].

mod calculator;
mod error;
pub mod eval;
pub mod format;
mod keypad;
pub mod lexer;
mod number;
pub mod parser;
pub mod programmer;

pub use calculator::{convert, Calculator, HistoryEntry, Mode, Settings, Value};
pub use error::{CalcError, Result};
pub use eval::AngleUnit;
pub use format::{format_fraction, format_number, FormatOptions};
pub use keypad::{Function, Key, Keypad};
pub use lexer::{Base, Op};
pub use number::{Number, Rational, MAX_BITS};
pub use programmer::{representations, toggle_bit, IntMode, Representations, WordWidth};
/// English texts; German is the source language.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

#[cfg(test)]
mod tests {
    #[test]
    fn english_catalog_is_complete() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        pinkstar_i18n::check::assert_complete(&src, super::CATALOG_EN);
    }
}
