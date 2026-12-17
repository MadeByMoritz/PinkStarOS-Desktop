// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Tokenizer for both modes.
//!
//! Numbers accept `.` and `,` as decimal separator (German and English
//! input alike), so function arguments are separated by `;`. Thin spaces,
//! narrow no-break spaces and apostrophes inside a number group digits and
//! are ignored. In programmer mode numbers are integers in the current base
//! or carry a `0x`, `0o`, `0b` (or `0d`) prefix.

use num_bigint::BigInt;

use crate::{
    error::{CalcError, Result},
    number::{Number, Rational},
};

/// Binary and unary operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`, `×`, `·`
    Mul,
    /// `/`, `÷`
    Div,
    /// `^`, `**` (scientific mode)
    Pow,
    /// `mod` (both modes), `%` (programmer mode)
    Mod,
    /// `&`, `and`
    And,
    /// `|`, `or`
    Or,
    /// `xor`, `^` (programmer mode)
    Xor,
    /// `~`, `not`
    Not,
    /// `nand`
    Nand,
    /// `nor`
    Nor,
    /// `<<`, `shl`
    Shl,
    /// `>>`, `shr`
    Shr,
    /// `rol`
    Rol,
    /// `ror`
    Ror,
}

impl Op {
    /// The symbol used when a token list is shown as text.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "−",
            Self::Mul => "×",
            Self::Div => "÷",
            Self::Pow => "^",
            Self::Mod => "mod",
            Self::And => "and",
            Self::Or => "or",
            Self::Xor => "xor",
            Self::Not => "not",
            Self::Nand => "nand",
            Self::Nor => "nor",
            Self::Shl => "<<",
            Self::Shr => ">>",
            Self::Rol => "rol",
            Self::Ror => "ror",
        }
    }
}

/// Kind of a token.
#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    /// A number (scientific mode).
    Num(Number),
    /// An integer bit pattern (programmer mode).
    Int(u128),
    /// A function or constant name.
    Ident(String),
    /// An operator.
    Op(Op),
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `;` between function arguments.
    Sep,
    /// `!`
    Factorial,
    /// `%` (scientific mode)
    Percent,
    /// `²`
    Square,
    /// `³`
    Cube,
    /// `√`
    Sqrt,
}

/// A token and its character position in the input.
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    /// What it is.
    pub tok: Tok,
    /// Character index in the input.
    pub pos: usize,
}

/// Number base of programmer mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Base {
    /// Base 2.
    Bin,
    /// Base 8.
    Oct,
    /// Base 10.
    #[default]
    Dec,
    /// Base 16.
    Hex,
}

impl Base {
    /// The radix.
    pub fn radix(self) -> u32 {
        match self {
            Self::Bin => 2,
            Self::Oct => 8,
            Self::Dec => 10,
            Self::Hex => 16,
        }
    }
}

/// Which syntax to tokenize.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LexMode {
    /// Decimal numbers, `^` is power, `%` is percent.
    Scientific,
    /// Integers in a base, `^` is xor, `%` is modulo.
    Programmer(Base),
}

fn is_group_char(c: char) -> bool {
    matches!(c, '\u{2009}' | '\u{202F}' | '\'' | '_')
}

fn syntax(position: usize, message: &'static str) -> CalcError {
    CalcError::Syntax { position, message }
}

/// Splits `input` into tokens.
pub fn tokenize(input: &str, mode: LexMode) -> Result<Vec<Token>> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c.is_whitespace() && !is_group_char(c) {
            i += 1;
            continue;
        }
        let programmer = matches!(mode, LexMode::Programmer(_));
        let tok = match c {
            '0'..='9' | '.' | ',' if !programmer => {
                let (num, next) = scan_decimal(&chars, i)?;
                i = next;
                Tok::Num(num)
            }
            '+' => {
                i += 1;
                Tok::Op(Op::Add)
            }
            '-' | '−' => {
                i += 1;
                Tok::Op(Op::Sub)
            }
            '*' if chars.get(i + 1) == Some(&'*') && !programmer => {
                i += 2;
                Tok::Op(Op::Pow)
            }
            '*' | '×' | '·' | '⋅' => {
                i += 1;
                Tok::Op(Op::Mul)
            }
            '/' | '÷' | ':' => {
                i += 1;
                Tok::Op(Op::Div)
            }
            '^' => {
                i += 1;
                Tok::Op(if programmer { Op::Xor } else { Op::Pow })
            }
            '%' => {
                i += 1;
                if programmer {
                    Tok::Op(Op::Mod)
                } else {
                    Tok::Percent
                }
            }
            '(' => {
                i += 1;
                Tok::LParen
            }
            ')' => {
                i += 1;
                Tok::RParen
            }
            ';' => {
                i += 1;
                Tok::Sep
            }
            '!' => {
                i += 1;
                Tok::Factorial
            }
            '²' => {
                i += 1;
                Tok::Square
            }
            '³' => {
                i += 1;
                Tok::Cube
            }
            '√' => {
                i += 1;
                Tok::Sqrt
            }
            '∛' => {
                i += 1;
                Tok::Ident("cbrt".into())
            }
            'π' => {
                i += 1;
                Tok::Ident("pi".into())
            }
            '&' if programmer => {
                i += 1;
                Tok::Op(Op::And)
            }
            '|' if programmer => {
                i += 1;
                Tok::Op(Op::Or)
            }
            '~' if programmer => {
                i += 1;
                Tok::Op(Op::Not)
            }
            '<' if programmer && chars.get(i + 1) == Some(&'<') => {
                i += 2;
                Tok::Op(Op::Shl)
            }
            '>' if programmer && chars.get(i + 1) == Some(&'>') => {
                i += 2;
                Tok::Op(Op::Shr)
            }
            c if c.is_alphanumeric() || c == '_' => {
                let mut end = i;
                while end < chars.len()
                    && (chars[end].is_alphanumeric()
                        || chars[end] == '_'
                        || is_group_char(chars[end]))
                {
                    end += 1;
                }
                let word: String = chars[i..end].iter().collect();
                let lower = word.to_lowercase();
                let tok = if let Some(op) = word_op(&lower, programmer) {
                    op
                } else if let LexMode::Programmer(base) = mode {
                    Tok::Int(parse_int(&word, base, start)?)
                } else {
                    let cleaned: String = word.chars().filter(|c| !is_group_char(*c)).collect();
                    Tok::Ident(cleaned.to_lowercase())
                };
                i = end;
                tok
            }
            _ => return Err(syntax(start, "unexpected character")),
        };
        out.push(Token { tok, pos: start });
    }
    Ok(out)
}

fn word_op(word: &str, programmer: bool) -> Option<Tok> {
    let op = match word {
        "mod" => Op::Mod,
        "and" if programmer => Op::And,
        "or" if programmer => Op::Or,
        "xor" if programmer => Op::Xor,
        "not" if programmer => Op::Not,
        "nand" if programmer => Op::Nand,
        "nor" if programmer => Op::Nor,
        "shl" if programmer => Op::Shl,
        "shr" if programmer => Op::Shr,
        "rol" if programmer => Op::Rol,
        "ror" if programmer => Op::Ror,
        _ => return None,
    };
    Some(Tok::Op(op))
}

/// Parses an integer literal of programmer mode, with an optional base
/// prefix. Values up to 128 bits are kept; the word width applies later.
fn parse_int(word: &str, base: Base, pos: usize) -> Result<u128> {
    let cleaned: String = word.chars().filter(|c| !is_group_char(*c)).collect();
    let lower = cleaned.to_lowercase();
    let (radix, digits) = match lower.get(..2) {
        Some("0x") => (16, &lower[2..]),
        Some("0b") if base != Base::Hex => (2, &lower[2..]),
        Some("0o") => (8, &lower[2..]),
        Some("0d") if base != Base::Hex => (10, &lower[2..]),
        _ => (base.radix(), lower.as_str()),
    };
    if digits.is_empty() {
        return Err(syntax(pos, "digits expected"));
    }
    let mut v: u128 = 0;
    for c in digits.chars() {
        let d = c
            .to_digit(radix)
            .ok_or(CalcError::InvalidInteger("digit not valid in this base"))?;
        v = v
            .checked_mul(u128::from(radix))
            .and_then(|v| v.checked_add(u128::from(d)))
            .ok_or(CalcError::InvalidInteger("number too long"))?;
    }
    Ok(v)
}

/// Scans a decimal number starting at `i`: digits, one decimal separator,
/// digit group characters and an exponent (`e` followed by digits, so `2e`
/// stays two times e).
fn scan_decimal(chars: &[char], mut i: usize) -> Result<(Number, usize)> {
    let start = i;
    let mut digits = String::new();
    let mut frac_len: i64 = 0;
    let mut seen_point = false;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            digits.push(c);
            if seen_point {
                frac_len += 1;
            }
        } else if (c == '.' || c == ',') && !seen_point {
            seen_point = true;
        } else if (c == '.' || c == ',') && seen_point {
            return Err(syntax(i, "second decimal separator"));
        } else if is_group_char(c) && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()) {
            // digit grouping, skipped
        } else {
            break;
        }
        i += 1;
    }
    if digits.is_empty() {
        return Err(syntax(start, "digits expected"));
    }
    let mut exp: i64 = 0;
    if matches!(chars.get(i), Some('e') | Some('E')) {
        let mut j = i + 1;
        let neg = match chars.get(j) {
            Some('-') | Some('−') => {
                j += 1;
                true
            }
            Some('+') => {
                j += 1;
                false
            }
            _ => false,
        };
        if chars.get(j).is_some_and(|c| c.is_ascii_digit()) {
            let mut e: i64 = 0;
            while let Some(d) = chars.get(j).and_then(|c| c.to_digit(10)) {
                e = e
                    .checked_mul(10)
                    .and_then(|e| e.checked_add(i64::from(d)))
                    .ok_or(CalcError::Overflow)?;
                j += 1;
            }
            exp = if neg { -e } else { e };
            i = j;
        }
    }
    let mantissa: BigInt = digits
        .parse()
        .map_err(|_| syntax(start, "invalid number"))?;
    let r = Rational::from_decimal(mantissa, exp - frac_len)?;
    Ok((Number::exact(r)?, i))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(input: &str, mode: LexMode) -> Vec<Tok> {
        tokenize(input, mode)
            .unwrap_or_else(|e| panic!("{input}: {e}"))
            .into_iter()
            .map(|t| t.tok)
            .collect()
    }

    fn num(n: i64, d: i64) -> Tok {
        Tok::Num(Number::Exact(
            Rational::new(BigInt::from(n), BigInt::from(d)).unwrap_or_else(|e| panic!("{e}")),
        ))
    }

    #[test]
    fn decimal_separators_and_grouping() {
        let s = LexMode::Scientific;
        assert_eq!(kinds("0.1", s), [num(1, 10)]);
        assert_eq!(kinds("0,1", s), [num(1, 10)]);
        assert_eq!(kinds(",5", s), [num(1, 2)]);
        assert_eq!(kinds("1\u{202F}000\u{202F}000", s), [num(1_000_000, 1)]);
        assert_eq!(kinds("1'234.5", s), [num(12345, 10)]);
        assert_eq!(kinds("2.5e3", s), [num(2500, 1)]);
        assert_eq!(kinds("1E-2", s), [num(1, 100)]);
        assert_eq!(kinds("2e", s), [num(2, 1), Tok::Ident("e".into())]);
        assert!(tokenize("1.2.3", s).is_err());
        assert!(tokenize("1,2,3", s).is_err());
    }

    #[test]
    fn operators_and_symbols() {
        let s = LexMode::Scientific;
        assert_eq!(
            kinds("2×3÷4−1+2**2^π√9²³!%", s),
            [
                num(2, 1),
                Tok::Op(Op::Mul),
                num(3, 1),
                Tok::Op(Op::Div),
                num(4, 1),
                Tok::Op(Op::Sub),
                num(1, 1),
                Tok::Op(Op::Add),
                num(2, 1),
                Tok::Op(Op::Pow),
                num(2, 1),
                Tok::Op(Op::Pow),
                Tok::Ident("pi".into()),
                Tok::Sqrt,
                num(9, 1),
                Tok::Square,
                Tok::Cube,
                Tok::Factorial,
                Tok::Percent,
            ]
        );
        assert_eq!(
            kinds("SIN(30) mod 7", s),
            [
                Tok::Ident("sin".into()),
                Tok::LParen,
                num(30, 1),
                Tok::RParen,
                Tok::Op(Op::Mod),
                num(7, 1)
            ]
        );
        assert!(matches!(
            tokenize("2 $ 3", s),
            Err(CalcError::Syntax { position: 2, .. })
        ));
    }

    #[test]
    fn programmer_tokens() {
        let hex = LexMode::Programmer(Base::Hex);
        assert_eq!(
            kinds("FF and 0b101 ^ ~1 << 2 % 0o17", hex),
            // In hex, "0b101" is the number B101, not a binary prefix.
            [
                Tok::Int(255),
                Tok::Op(Op::And),
                Tok::Int(0xB101),
                Tok::Op(Op::Xor),
                Tok::Op(Op::Not),
                Tok::Int(1),
                Tok::Op(Op::Shl),
                Tok::Int(2),
                Tok::Op(Op::Mod),
                Tok::Int(15)
            ]
        );
        let dec = LexMode::Programmer(Base::Dec);
        assert_eq!(kinds("0xff", dec), [Tok::Int(255)]);
        assert_eq!(kinds("1_000", dec), [Tok::Int(1000)]);
        assert!(matches!(
            tokenize("12A", dec),
            Err(CalcError::InvalidInteger(_))
        ));
        let bin = LexMode::Programmer(Base::Bin);
        assert_eq!(
            kinds("1010 xor 11", bin),
            [Tok::Int(10), Tok::Op(Op::Xor), Tok::Int(3)]
        );
        assert!(tokenize("102", bin).is_err());
        // "bad" in hex is a number, "abc" too; "add" is not an operator.
        assert_eq!(kinds("bad", hex), [Tok::Int(0xBAD)]);
    }
}
