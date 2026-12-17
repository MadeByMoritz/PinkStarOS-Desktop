// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Errors of the calculator.

use std::fmt;

/// What went wrong while parsing or evaluating.
///
/// The variants are fine-grained so a UI can show its own translated text;
/// `Display` gives a short English message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalcError {
    /// Division (or modulo) by zero.
    DivisionByZero,
    /// The argument is outside the domain of the function, for example
    /// `sqrt(-1)`, `ln(0)`, `asin(2)` or `tan(90°)`.
    Domain(&'static str),
    /// The result is too large to represent.
    Overflow,
    /// The factorial needs a natural number.
    FactorialArgument,
    /// Malformed input at the given character position.
    Syntax {
        /// Character index into the input (0-based).
        position: usize,
        /// What was expected or found.
        message: &'static str,
    },
    /// An unknown function or constant name.
    UnknownName(String),
    /// A function received the wrong number of arguments.
    ArgumentCount {
        /// Function name.
        function: &'static str,
        /// What it accepts.
        expected: &'static str,
    },
    /// Nothing to evaluate.
    Empty,
    /// A value does not fit the word width in programmer mode, or a digit
    /// is invalid for the base.
    InvalidInteger(&'static str),
}

impl fmt::Display for CalcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DivisionByZero => f.write_str("division by zero"),
            Self::Domain(what) => write!(f, "invalid input: {what}"),
            Self::Overflow => f.write_str("result too large"),
            Self::FactorialArgument => f.write_str("factorial is only defined for natural numbers"),
            Self::Syntax { position, message } => {
                write!(f, "syntax error at position {}: {message}", position + 1)
            }
            Self::UnknownName(n) => write!(f, "unknown name \"{n}\""),
            Self::ArgumentCount { function, expected } => {
                write!(f, "{function} takes {expected}")
            }
            Self::Empty => f.write_str("nothing to calculate"),
            Self::InvalidInteger(what) => write!(f, "invalid integer: {what}"),
        }
    }
}

impl std::error::Error for CalcError {}

/// Result alias.
pub type Result<T> = std::result::Result<T, CalcError>;
