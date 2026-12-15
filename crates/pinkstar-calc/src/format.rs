// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Display of numbers.
//!
//! Exact values are shown exactly when their decimal expansion ends within
//! the configured number of significant digits (`1/8 = 0,125`) and whole
//! numbers up to `max_integer_digits` digits are shown in full. Everything
//! else is rounded to `significant_digits` (approximate values to at most
//! 15, the reliable precision of a double), halves away from zero, with
//! trailing zeros removed. Very large or very small magnitudes switch to
//! scientific notation (`1,5e-12`).

use num_bigint::BigInt;
use num_integer::Integer;
use num_traits::{Signed, Zero};

use crate::number::{pow10, Number, Rational};

/// How numbers are written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatOptions {
    /// Decimal separator, `,` for German.
    pub decimal_separator: char,
    /// Thousands separator for the integer part, `None` for no grouping.
    pub grouping: Option<char>,
    /// Significant digits of rounded results.
    pub significant_digits: usize,
    /// Whole numbers with more digits switch to scientific notation.
    pub max_integer_digits: usize,
    /// Magnitudes below `10^min_exponent` switch to scientific notation.
    pub min_exponent: i32,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            decimal_separator: ',',
            grouping: Some('.'),
            significant_digits: 15,
            max_integer_digits: 20,
            min_exponent: -9,
        }
    }
}

impl FormatOptions {
    /// English style: `1,234.5`.
    pub fn english() -> Self {
        Self {
            decimal_separator: '.',
            grouping: Some(','),
            ..Self::default()
        }
    }

    /// No grouping, `.` as decimal separator: text that parses back
    /// unambiguously (for the clipboard).
    pub fn plain() -> Self {
        Self {
            decimal_separator: '.',
            grouping: None,
            ..Self::default()
        }
    }
}

/// Inserts `sep` every three digits from the right.
pub fn group_digits(digits: &str, sep: Option<char>) -> String {
    let Some(sep) = sep else {
        return digits.to_owned();
    };
    let n = digits.chars().count();
    let mut out = String::with_capacity(digits.len() + n / 3 * sep.len_utf8());
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (n - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// Whether the decimal expansion of `1/den` terminates.
fn terminates(den: &BigInt) -> bool {
    let mut d = den.clone();
    for p in [2u8, 5] {
        let p = BigInt::from(p);
        while (&d % &p).is_zero() {
            d /= &p;
        }
    }
    d == BigInt::from(1)
}

/// Digits and decimal exponent of `|r|` rounded to `sig` significant
/// digits: the value is `0.d1d2… × 10^(exp+1)`, i.e. `d1` sits at
/// `10^exp`. Trailing zeros are removed.
fn round_significant(r: &Rational, sig: usize) -> (String, i64) {
    let abs = r.abs();
    let mut e = abs.floor_log10();
    let shift = sig as i64 - 1 - e;
    let scaled = if shift >= 0 {
        abs.mul(&Rational::from_int(pow10(shift as u64)))
    } else {
        abs.div(&Rational::from_int(pow10((-shift) as u64)))
            .unwrap_or_else(|_| Rational::zero())
    };
    let mut digits = scaled.round().to_string();
    if digits.len() > sig {
        // 9.99… rounded up to 10.0…
        e += 1;
        digits.truncate(sig);
    }
    let trimmed = digits.trim_end_matches('0');
    let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
    (trimmed.to_owned(), e)
}

/// Digits of an exact terminating value: integer part and fraction, or
/// `None` when it does not terminate within `max_frac` places.
fn exact_decimal(r: &Rational, max_frac: usize) -> Option<(String, String)> {
    if !terminates(r.denom()) {
        return None;
    }
    let abs = r.abs();
    let (int, rem) = abs.numer().div_rem(abs.denom());
    let mut frac = String::new();
    let mut rem = rem;
    let ten = BigInt::from(10);
    while !rem.is_zero() {
        if frac.len() >= max_frac {
            return None;
        }
        rem *= &ten;
        let (d, r2) = rem.div_rem(abs.denom());
        frac.push_str(&d.to_string());
        rem = r2;
    }
    Some((int.to_string(), frac))
}

fn assemble(neg: bool, int: &str, frac: &str, o: &FormatOptions) -> String {
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    s.push_str(&group_digits(int, o.grouping));
    if !frac.is_empty() {
        s.push(o.decimal_separator);
        s.push_str(frac);
    }
    s
}

fn scientific(neg: bool, digits: &str, exp: i64, o: &FormatOptions) -> String {
    let (first, rest) = digits.split_at(1);
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    s.push_str(first);
    if !rest.is_empty() {
        s.push(o.decimal_separator);
        s.push_str(rest);
    }
    s.push('e');
    s.push_str(&exp.to_string());
    s
}

/// Formats a number for display.
pub fn format_number(n: &Number, o: &FormatOptions) -> String {
    let sig = match n {
        Number::Exact(_) => o.significant_digits.max(1),
        Number::Approx(_) => o.significant_digits.clamp(1, 15),
    };
    let Some(r) = n.to_rational() else {
        return "NaN".into();
    };
    if r.is_zero() {
        return "0".into();
    }
    let neg = r.is_negative();
    let max_int = o.max_integer_digits.max(1);
    if n.is_exact() {
        let e = r.abs().floor_log10();
        if r.is_integer() && e < max_int as i64 {
            return assemble(neg, &r.numer().abs().to_string(), "", o);
        }
        // Terminating decimals within the significant digits are exact.
        if e >= i64::from(o.min_exponent) && e < max_int as i64 {
            let frac_room = (sig as i64 - 1 - e).max(0) as usize;
            if let Some((int, frac)) = exact_decimal(&r, frac_room) {
                let significant = int.trim_start_matches('0').len()
                    + if int == "0" {
                        frac.trim_start_matches('0').len()
                    } else {
                        frac.len()
                    };
                if significant <= sig {
                    return assemble(neg, &int, &frac, o);
                }
            }
        }
    }
    let (digits, e) = round_significant(&r, sig);
    if e >= sig as i64 || e >= max_int as i64 || e < i64::from(o.min_exponent) {
        return scientific(neg, &digits, e, o);
    }
    if e >= 0 {
        let int_len = (e + 1) as usize;
        let (int, frac) = if digits.len() > int_len {
            digits.split_at(int_len)
        } else {
            (digits.as_str(), "")
        };
        let mut int = int.to_owned();
        while int.len() < int_len {
            int.push('0');
        }
        assemble(neg, &int, frac, o)
    } else {
        let zeros = "0".repeat((-e - 1) as usize);
        assemble(neg, "0", &format!("{zeros}{digits}"), o)
    }
}

/// An exact non-integer as a fraction (`-1/3`), for an optional fraction
/// display. `None` for integers and approximate values.
pub fn format_fraction(n: &Number) -> Option<String> {
    let r = n.as_exact()?;
    if r.is_integer() {
        return None;
    }
    Some(format!("{}/{}", r.numer(), r.denom()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(n: i64, d: i64) -> Number {
        Number::Exact(
            Rational::new(BigInt::from(n), BigInt::from(d)).unwrap_or_else(|e| panic!("{e}")),
        )
    }

    fn de(n: &Number) -> String {
        format_number(n, &FormatOptions::default())
    }

    #[test]
    fn exact_values() {
        assert_eq!(de(&q(3, 10)), "0,3");
        assert_eq!(de(&q(1, 8)), "0,125");
        assert_eq!(de(&q(-1234567, 100)), "-12.345,67");
        assert_eq!(de(&q(1, 3)), "0,333333333333333");
        assert_eq!(de(&q(2, 3)), "0,666666666666667");
        assert_eq!(de(&q(1, 1024)), "0,0009765625");
        assert_eq!(de(&q(0, 1)), "0");
        assert_eq!(de(&Number::from(1_000_000)), "1.000.000");
        assert_eq!(de(&Number::from(i64::MAX)), "9.223.372.036.854.775.807");
        assert_eq!(de(&q(1, 1_000_000_000)), "0,000000001");
        assert_eq!(de(&q(1, 10_000_000_000)), "1e-10");
        assert_eq!(de(&q(100_000_000_000_000_001, 10)), "1e16");
    }

    #[test]
    fn approximate_values() {
        assert_eq!(de(&Number::Approx(0.1 + 0.2)), "0,3");
        assert_eq!(de(&Number::Approx(2f64.sqrt() * 2f64.sqrt())), "2");
        assert_eq!(
            de(&Number::Approx(std::f64::consts::PI)),
            "3,14159265358979"
        );
        assert_eq!(de(&Number::Approx(-1.5e-12)), "-1,5e-12");
        assert_eq!(de(&Number::Approx(6.02214076e23)), "6,02214076e23");
        assert_eq!(de(&Number::Approx(9.9999999999999999)), "10");
        assert_eq!(de(&Number::Approx(123456.0)), "123.456");
    }

    #[test]
    fn options() {
        let en = FormatOptions::english();
        assert_eq!(format_number(&q(-1234567, 100), &en), "-12,345.67");
        assert_eq!(
            format_number(&q(-1234567, 100), &FormatOptions::plain()),
            "-12345.67"
        );
        let few = FormatOptions {
            significant_digits: 4,
            grouping: Some('\u{202F}'),
            ..FormatOptions::default()
        };
        assert_eq!(format_number(&q(2, 3), &few), "0,6667");
        assert_eq!(format_number(&q(123456789, 1000), &few), "1,235e5");
        assert_eq!(format_number(&Number::from(12345), &few), "12\u{202F}345");
        assert_eq!(group_digits("1234567", Some('.')), "1.234.567");
        assert_eq!(group_digits("123", Some('.')), "123");
        assert_eq!(group_digits("12", None), "12");
        assert_eq!(format_fraction(&q(-2, 6)).as_deref(), Some("-1/3"));
        assert_eq!(format_fraction(&q(4, 2)), None);
        assert_eq!(format_fraction(&Number::Approx(0.5)), None);
    }
}
