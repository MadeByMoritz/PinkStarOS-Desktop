// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Programmer mode: integers of a fixed word width in two's complement.
//!
//! Arithmetic wraps around at the word width, as on a hardware register
//! (and as other desktop calculators do). Literals must fit the width
//! (as unsigned or signed value), so `FF` is accepted in 8 bits and means
//! -1 when signed, while `256` is rejected. Division truncates towards
//! zero; the remainder takes the sign of the dividend (as in C). Right
//! shifts are arithmetic for signed and logical for unsigned values;
//! shifts by the width or more give 0 (or -1 for negative signed values).

use crate::{
    error::{CalcError, Result},
    format::group_digits,
    lexer::{Base, Op},
    parser::Expr,
};

/// Register size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WordWidth {
    /// Byte.
    W8,
    /// Word.
    W16,
    /// Double word.
    W32,
    /// Quad word.
    #[default]
    W64,
}

impl WordWidth {
    /// Size in bits.
    pub fn bits(self) -> u32 {
        match self {
            Self::W8 => 8,
            Self::W16 => 16,
            Self::W32 => 32,
            Self::W64 => 64,
        }
    }

    /// All bits set.
    pub fn mask(self) -> u64 {
        u64::MAX >> (64 - self.bits())
    }
}

/// Settings of programmer mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct IntMode {
    /// Register size.
    pub width: WordWidth,
    /// Interpret the top bit as sign.
    pub signed: bool,
    /// Base for input without prefix and for the main display.
    pub base: Base,
}

impl IntMode {
    /// Cuts a bit pattern to the word width.
    pub fn wrap(&self, v: u64) -> u64 {
        v & self.width.mask()
    }

    /// The pattern as a signed number (sign-extended from the width).
    pub fn to_signed(&self, bits: u64) -> i64 {
        let shift = 64 - self.width.bits();
        ((bits << shift) as i64) >> shift
    }

    fn is_negative(&self, bits: u64) -> bool {
        self.signed && self.to_signed(bits) < 0
    }

    /// Converts a value from another width or a number from scientific
    /// mode (already an integer bit pattern) to this mode.
    pub fn from_i128(&self, v: i128) -> u64 {
        self.wrap(v as u64)
    }

    /// The value as a mathematical integer under the current signedness.
    pub fn value(&self, bits: u64) -> i128 {
        if self.signed {
            i128::from(self.to_signed(bits))
        } else {
            i128::from(self.wrap(bits))
        }
    }
}

/// Evaluates a programmer expression to a bit pattern.
pub fn eval_int(e: &Expr, m: &IntMode) -> Result<u64> {
    match e {
        Expr::Int(v) => {
            if *v > u128::from(m.width.mask()) {
                return Err(CalcError::InvalidInteger("does not fit the word width"));
            }
            Ok(*v as u64)
        }
        Expr::Num(n) => match n.to_i64() {
            Some(v) => Ok(m.from_i128(i128::from(v))),
            None => Err(CalcError::InvalidInteger("not an integer")),
        },
        Expr::Neg(a) => Ok(m.wrap(eval_int(a, m)?.wrapping_neg())),
        Expr::Not(a) => Ok(m.wrap(!eval_int(a, m)?)),
        Expr::Bin(op, a, b) => {
            let x = eval_int(a, m)?;
            let y = eval_int(b, m)?;
            binary(*op, x, y, m)
        }
        Expr::Name(n) => Err(CalcError::UnknownName(n.clone())),
        Expr::Percent(_) | Expr::Factorial(_) | Expr::Call(..) => Err(CalcError::Syntax {
            position: 0,
            message: "not available in programmer mode",
        }),
    }
}

/// Applies a binary operator to two bit patterns.
pub fn binary(op: Op, x: u64, y: u64, m: &IntMode) -> Result<u64> {
    let bits = m.width.bits();
    let r = match op {
        Op::Add => x.wrapping_add(y),
        Op::Sub => x.wrapping_sub(y),
        Op::Mul => x.wrapping_mul(y),
        Op::Div | Op::Mod => {
            if m.wrap(y) == 0 {
                return Err(CalcError::DivisionByZero);
            }
            if m.signed {
                let (a, b) = (m.to_signed(x), m.to_signed(y));
                (if op == Op::Div {
                    a.wrapping_div(b)
                } else {
                    a.wrapping_rem(b)
                }) as u64
            } else {
                let (a, b) = (m.wrap(x), m.wrap(y));
                if op == Op::Div {
                    a / b
                } else {
                    a % b
                }
            }
        }
        Op::And => x & y,
        Op::Or => x | y,
        Op::Xor => x ^ y,
        Op::Nand => !(x & y),
        Op::Nor => !(x | y),
        Op::Shl => {
            let n = m.wrap(y);
            if n >= u64::from(bits) {
                0
            } else {
                x << n
            }
        }
        Op::Shr => {
            let n = m.wrap(y);
            let neg = m.is_negative(x);
            if n >= u64::from(bits) {
                if neg {
                    u64::MAX
                } else {
                    0
                }
            } else if m.signed {
                (m.to_signed(x) >> n) as u64
            } else {
                m.wrap(x) >> n
            }
        }
        Op::Rol | Op::Ror => {
            let n = (m.wrap(y) % u64::from(bits)) as u32;
            let v = m.wrap(x);
            if n == 0 {
                v
            } else if op == Op::Rol {
                (v << n) | (v >> (bits - n))
            } else {
                (v >> n) | (v << (bits - n))
            }
        }
        Op::Pow | Op::Not => {
            return Err(CalcError::Syntax {
                position: 0,
                message: "not available in programmer mode",
            })
        }
    };
    Ok(m.wrap(r))
}

/// Writes a bit pattern in a base. Decimal honours the signedness and
/// uses `decimal_group` every three digits; the other bases show the raw
/// pattern, grouped by four (hex, binary) or three (octal) digits with a
/// space when `group` is set.
pub fn format_int(
    bits: u64,
    base: Base,
    m: &IntMode,
    group: bool,
    decimal_group: Option<char>,
) -> String {
    let v = m.wrap(bits);
    match base {
        Base::Dec => {
            let n = m.value(v);
            let digits = n.unsigned_abs().to_string();
            let grouped = group_digits(&digits, if group { decimal_group } else { None });
            if n < 0 {
                format!("-{grouped}")
            } else {
                grouped
            }
        }
        Base::Hex | Base::Oct | Base::Bin => {
            let (s, step) = match base {
                Base::Hex => (format!("{v:X}"), 4),
                Base::Oct => (format!("{v:o}"), 3),
                _ => (format!("{v:b}"), 4),
            };
            if !group {
                return s;
            }
            let n = s.len();
            let mut out = String::with_capacity(n + n / step);
            for (i, c) in s.chars().enumerate() {
                if i > 0 && (n - i) % step == 0 {
                    out.push(' ');
                }
                out.push(c);
            }
            out
        }
    }
}

/// One value in all four bases, for the usual side panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Representations {
    /// Hexadecimal.
    pub hex: String,
    /// Decimal (signed if the mode is).
    pub dec: String,
    /// Octal.
    pub oct: String,
    /// Binary, padded to the word width.
    pub bin: String,
}

/// All four representations with grouping.
pub fn representations(bits: u64, m: &IntMode, decimal_group: Option<char>) -> Representations {
    let v = m.wrap(bits);
    let width = m.width.bits() as usize;
    let raw_bin = format!("{v:0width$b}");
    let mut bin = String::with_capacity(width + width / 4);
    for (i, c) in raw_bin.chars().enumerate() {
        if i > 0 && i % 4 == 0 {
            bin.push(' ');
        }
        bin.push(c);
    }
    Representations {
        hex: format_int(v, Base::Hex, m, true, None),
        dec: format_int(v, Base::Dec, m, true, decimal_group),
        oct: format_int(v, Base::Oct, m, true, None),
        bin,
    }
}

/// Flips one bit (0 = least significant), for a clickable bit display.
pub fn toggle_bit(bits: u64, bit: u32, m: &IntMode) -> u64 {
    if bit >= m.width.bits() {
        return m.wrap(bits);
    }
    m.wrap(bits ^ (1u64 << bit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        lexer::{tokenize, LexMode},
        parser::parse_programmer,
    };

    fn run(s: &str, m: IntMode) -> Result<u64> {
        let toks = tokenize(s, LexMode::Programmer(m.base))?;
        eval_int(&parse_programmer(&toks)?, &m)
    }

    fn mode(width: WordWidth, signed: bool, base: Base) -> IntMode {
        IntMode {
            width,
            signed,
            base,
        }
    }

    #[test]
    fn arithmetic_wraps() {
        let u8m = mode(WordWidth::W8, false, Base::Dec);
        assert_eq!(run("200 + 100", u8m), Ok(44));
        assert_eq!(run("0 - 1", u8m), Ok(255));
        assert_eq!(run("16 * 16", u8m), Ok(0));
        assert_eq!(
            run("256", u8m),
            Err(CalcError::InvalidInteger("does not fit the word width"))
        );
        let s8 = mode(WordWidth::W8, true, Base::Dec);
        assert_eq!(run("127 + 1", s8).map(|v| s8.to_signed(v)), Ok(-128));
        assert_eq!(run("-7 / 2", s8).map(|v| s8.to_signed(v)), Ok(-3));
        assert_eq!(run("-7 % 2", s8).map(|v| s8.to_signed(v)), Ok(-1));
        assert_eq!(run("-128 / -1", s8).map(|v| s8.to_signed(v)), Ok(-128));
        assert_eq!(run("5 / 0", s8), Err(CalcError::DivisionByZero));
        assert_eq!(run("5 mod 0", u8m), Err(CalcError::DivisionByZero));
        let u64m = mode(WordWidth::W64, false, Base::Dec);
        assert_eq!(run("18446744073709551615 + 1", u64m), Ok(0));
        assert_eq!(run("10 / 3", u64m), Ok(3));
    }

    #[test]
    fn bit_operations() {
        let h16 = mode(WordWidth::W16, false, Base::Hex);
        assert_eq!(run("F0F0 & FF00", h16), Ok(0xF000));
        assert_eq!(run("F0F0 | 0F0F", h16), Ok(0xFFFF));
        assert_eq!(run("F0F0 ^ FFFF", h16), Ok(0x0F0F));
        assert_eq!(run("F0F0 xor FFFF", h16), Ok(0x0F0F));
        assert_eq!(run("~0", h16), Ok(0xFFFF));
        assert_eq!(run("not 1", h16), Ok(0xFFFE));
        assert_eq!(run("FFFF nand 00FF", h16), Ok(0xFF00));
        assert_eq!(run("F000 nor 000F", h16), Ok(0x0FF0));
        assert_eq!(run("1 << F", h16), Ok(0x8000));
        assert_eq!(run("1 << 10", h16), Ok(0));
        assert_eq!(run("8000 >> F", h16), Ok(1));
        assert_eq!(run("8001 rol 1", h16), Ok(0x0003));
        assert_eq!(run("8001 ror 1", h16), Ok(0xC000));
        assert_eq!(run("1234 rol 10", h16), Ok(0x1234));
        let s16 = mode(WordWidth::W16, true, Base::Hex);
        assert_eq!(run("8000 >> 4", s16), Ok(0xF800));
        assert_eq!(run("8000 >> 20", s16), Ok(0xFFFF));
        let b8 = mode(WordWidth::W8, false, Base::Bin);
        assert_eq!(run("1010 & 0110", b8), Ok(0b0010));
        let o32 = mode(WordWidth::W32, false, Base::Oct);
        assert_eq!(run("777 + 1", o32), Ok(0o1000));
        assert_eq!(run("0x10 + 0b1 + 0d10", o32), Ok(27));
    }

    #[test]
    fn formatting() {
        let s8 = mode(WordWidth::W8, true, Base::Dec);
        assert_eq!(format_int(0xFF, Base::Dec, &s8, true, Some('.')), "-1");
        assert_eq!(format_int(0xFF, Base::Hex, &s8, true, None), "FF");
        let u32m = mode(WordWidth::W32, false, Base::Hex);
        assert_eq!(
            format_int(0xDEADBEEF, Base::Hex, &u32m, true, None),
            "DEAD BEEF"
        );
        assert_eq!(
            format_int(0xDEADBEEF, Base::Dec, &u32m, true, Some('.')),
            "3.735.928.559"
        );
        assert_eq!(format_int(8, Base::Oct, &u32m, true, None), "10");
        assert_eq!(format_int(0b10011, Base::Bin, &u32m, true, None), "1 0011");
        let r = representations(5, &mode(WordWidth::W8, false, Base::Dec), None);
        assert_eq!(r.bin, "0000 0101");
        assert_eq!(r.hex, "5");
        assert_eq!(toggle_bit(0, 7, &s8), 0x80);
        assert_eq!(toggle_bit(0x80, 7, &s8), 0);
        assert_eq!(toggle_bit(1, 9, &s8), 1);
        let s64 = mode(WordWidth::W64, true, Base::Dec);
        assert_eq!(format_int(u64::MAX, Base::Dec, &s64, false, None), "-1");
        assert_eq!(s64.value(1u64 << 63), i128::from(i64::MIN));
        assert_eq!(s8.from_i128(-2), 0xFE);
    }
}
