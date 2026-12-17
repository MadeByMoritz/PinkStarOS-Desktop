// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Numbers: exact rationals for the basic operations, binary floating
//! point only where a result is irrational anyway.
//!
//! A rational with big integers represents every decimal input exactly
//! (`0.1` is `1/10`), so `0.1 + 0.2` is exactly `0.3` and `1/3 * 3` is
//! exactly `1`. Floating point enters through transcendental functions and
//! irrational roots; from then on the value is marked approximate and the
//! display rounds it to 15 significant digits.

use std::cmp::Ordering;

use num_bigint::BigInt;
use num_integer::Integer;
use num_traits::{One, Signed, ToPrimitive, Zero};

use crate::error::{CalcError, Result};

/// Largest size of numerator or denominator in bits (about 9 900 decimal
/// digits). Beyond it exact results turn approximate, or overflow if they
/// do not fit a double either. This bounds memory and time per operation.
pub const MAX_BITS: u64 = 32_768;

/// An exact fraction in lowest terms with a positive denominator.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Rational {
    num: BigInt,
    den: BigInt,
}

impl Rational {
    /// `num / den`, reduced. Fails for a zero denominator.
    pub fn new(num: BigInt, den: BigInt) -> Result<Self> {
        if den.is_zero() {
            return Err(CalcError::DivisionByZero);
        }
        Ok(Self::reduced(num, den))
    }

    fn reduced(mut num: BigInt, mut den: BigInt) -> Self {
        if den.is_negative() {
            num = -num;
            den = -den;
        }
        let g = num.gcd(&den);
        if !g.is_one() && !g.is_zero() {
            num /= &g;
            den /= &g;
        }
        Self { num, den }
    }

    /// An integer.
    pub fn from_int(v: impl Into<BigInt>) -> Self {
        Self {
            num: v.into(),
            den: BigInt::one(),
        }
    }

    /// Zero.
    pub fn zero() -> Self {
        Self::from_int(0)
    }

    /// `mantissa * 10^exp10`, the value of a decimal literal.
    pub fn from_decimal(mantissa: BigInt, exp10: i64) -> Result<Self> {
        if exp10.unsigned_abs() > MAX_BITS {
            return Err(CalcError::Overflow);
        }
        let p = pow10(exp10.unsigned_abs());
        Ok(if exp10 >= 0 {
            Self::from_int(mantissa * p)
        } else {
            Self::reduced(mantissa, p)
        })
    }

    /// The exact value of a finite double.
    pub fn from_f64(v: f64) -> Option<Self> {
        if !v.is_finite() {
            return None;
        }
        if v == 0.0 {
            return Some(Self::zero());
        }
        let bits = v.to_bits();
        let sign = if bits >> 63 == 0 { 1 } else { -1 };
        let exp = ((bits >> 52) & 0x7ff) as i64;
        let frac = bits & ((1u64 << 52) - 1);
        let (mantissa, exp) = if exp == 0 {
            (frac, -1074)
        } else {
            (frac | (1u64 << 52), exp - 1075)
        };
        let m = BigInt::from(mantissa) * sign;
        Some(if exp >= 0 {
            Self::from_int(m << exp as usize)
        } else {
            Self::reduced(m, BigInt::one() << (-exp) as usize)
        })
    }

    /// Numerator.
    pub fn numer(&self) -> &BigInt {
        &self.num
    }

    /// Denominator, always positive.
    pub fn denom(&self) -> &BigInt {
        &self.den
    }

    /// Zero?
    pub fn is_zero(&self) -> bool {
        self.num.is_zero()
    }

    /// Below zero?
    pub fn is_negative(&self) -> bool {
        self.num.is_negative()
    }

    /// Whole number?
    pub fn is_integer(&self) -> bool {
        self.den.is_one()
    }

    /// Size in bits of the larger of numerator and denominator.
    pub fn bits(&self) -> u64 {
        self.num.bits().max(self.den.bits())
    }

    /// Sum.
    pub fn add(&self, o: &Self) -> Self {
        if self.den == o.den {
            return Self::reduced(&self.num + &o.num, self.den.clone());
        }
        Self::reduced(&self.num * &o.den + &o.num * &self.den, &self.den * &o.den)
    }

    /// Difference.
    pub fn sub(&self, o: &Self) -> Self {
        self.add(&o.neg())
    }

    /// Product.
    pub fn mul(&self, o: &Self) -> Self {
        Self::reduced(&self.num * &o.num, &self.den * &o.den)
    }

    /// Quotient; fails for a zero divisor.
    pub fn div(&self, o: &Self) -> Result<Self> {
        if o.is_zero() {
            return Err(CalcError::DivisionByZero);
        }
        Ok(Self::reduced(&self.num * &o.den, &self.den * &o.num))
    }

    /// Negation.
    pub fn neg(&self) -> Self {
        Self {
            num: -&self.num,
            den: self.den.clone(),
        }
    }

    /// Absolute value.
    pub fn abs(&self) -> Self {
        Self {
            num: self.num.abs(),
            den: self.den.clone(),
        }
    }

    /// Integer power. `None` when the result would exceed [`MAX_BITS`].
    pub fn pow_int(&self, e: i64) -> Result<Option<Self>> {
        if e == 0 {
            return Ok(Some(Self::from_int(1)));
        }
        if self.is_zero() {
            return if e < 0 {
                Err(CalcError::DivisionByZero)
            } else {
                Ok(Some(Self::zero()))
            };
        }
        let n = e.unsigned_abs();
        if self.bits().saturating_mul(n) > MAX_BITS {
            // A power of ±1 stays small however large the exponent.
            if self.num.abs().is_one() && self.den.is_one() {
                let odd = n % 2 == 1;
                return Ok(Some(Self::from_int(if odd && self.is_negative() {
                    -1
                } else {
                    1
                })));
            }
            return Ok(None);
        }
        let n32 = u32::try_from(n).map_err(|_| CalcError::Overflow)?;
        let num = num_traits::Pow::pow(&self.num, n32);
        let den = num_traits::Pow::pow(&self.den, n32);
        Ok(Some(if e > 0 {
            Self { num, den }
        } else {
            Self::reduced(den, num)
        }))
    }

    /// The exact `q`-th root of a non-negative value if numerator and
    /// denominator are both perfect powers.
    pub fn exact_root(&self, q: u32) -> Option<Self> {
        if q == 0 || self.is_negative() {
            return None;
        }
        let rn = self.num.nth_root(q);
        let rd = self.den.nth_root(q);
        let back_n = num_traits::Pow::pow(&rn, q);
        let back_d = num_traits::Pow::pow(&rd, q);
        (back_n == self.num && back_d == self.den).then_some(Self { num: rn, den: rd })
    }

    /// Largest integer not above the value.
    pub fn floor(&self) -> BigInt {
        self.num.div_floor(&self.den)
    }

    /// Smallest integer not below the value.
    pub fn ceil(&self) -> BigInt {
        -((-&self.num).div_floor(&self.den))
    }

    /// Integer part (towards zero).
    pub fn trunc(&self) -> BigInt {
        &self.num / &self.den
    }

    /// Nearest integer, halves away from zero (the school rule).
    pub fn round(&self) -> BigInt {
        let twice = &self.num * 2
            + if self.is_negative() {
                -&self.den
            } else {
                self.den.clone()
            };
        let d = &self.den * 2;
        &twice / &d
    }

    /// Nearest double.
    pub fn to_f64(&self) -> f64 {
        if self.is_zero() {
            return 0.0;
        }
        // Scale the quotient to about 64 significant bits, divide in
        // integers, then apply the power of two: one rounding in the
        // final conversion instead of three in num/den.
        let shift = 65 + self.den.bits() as i64 - self.num.bits() as i64;
        let n = self.num.abs();
        let q = if shift >= 0 {
            (n << shift as usize) / &self.den
        } else {
            n / (&self.den << (-shift) as usize)
        };
        let mag = q.to_f64().unwrap_or(f64::INFINITY);
        let v = ldexp(mag, -shift);
        if self.is_negative() {
            -v
        } else {
            v
        }
    }

    /// `floor(log10(|self|))` for a non-zero value.
    pub fn floor_log10(&self) -> i64 {
        let n = self.num.abs();
        // log10(2) ≈ 0.30103; the estimate is off by at most one.
        let mut e =
            ((n.bits() as f64 - self.den.bits() as f64) * std::f64::consts::LOG10_2).floor() as i64;
        loop {
            // Invariant sought: 10^e <= n/den < 10^(e+1)
            if cmp_pow10(&n, &self.den, e) == Ordering::Less {
                e -= 1;
            } else if cmp_pow10(&n, &self.den, e + 1) != Ordering::Less {
                e += 1;
            } else {
                return e;
            }
        }
    }
}

/// Compares `n/d` with `10^e`.
fn cmp_pow10(n: &BigInt, d: &BigInt, e: i64) -> Ordering {
    let p = pow10(e.unsigned_abs());
    if e >= 0 {
        n.cmp(&(d * p))
    } else {
        (n * p).cmp(d)
    }
}

/// `10^n`.
pub(crate) fn pow10(n: u64) -> BigInt {
    num_traits::Pow::pow(BigInt::from(10u8), n)
}

/// `x * 2^e` without intermediate overflow.
fn ldexp(mut x: f64, mut e: i64) -> f64 {
    while e > 1000 {
        x *= 2f64.powi(1000);
        e -= 1000;
        if x.is_infinite() {
            return x;
        }
    }
    while e < -1000 {
        x *= 2f64.powi(-1000);
        e += 1000;
        if x == 0.0 {
            return x;
        }
    }
    x * 2f64.powi(e as i32)
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> Ordering {
        (&self.num * &other.den).cmp(&(&other.num * &self.den))
    }
}

/// A calculator value.
#[derive(Clone, Debug, PartialEq)]
pub enum Number {
    /// Exact.
    Exact(Rational),
    /// Approximate (an irrational result or derived from one).
    Approx(f64),
}

impl Default for Number {
    fn default() -> Self {
        Self::zero()
    }
}

impl From<i64> for Number {
    fn from(v: i64) -> Self {
        Self::Exact(Rational::from_int(v))
    }
}

impl Number {
    /// Exact zero.
    pub fn zero() -> Self {
        Self::Exact(Rational::zero())
    }

    /// Wraps a double; NaN is a domain error and infinity an overflow.
    pub fn approx(v: f64) -> Result<Self> {
        if v.is_nan() {
            Err(CalcError::Domain("result is undefined"))
        } else if v.is_infinite() {
            Err(CalcError::Overflow)
        } else {
            Ok(Self::Approx(if v == 0.0 { 0.0 } else { v }))
        }
    }

    /// Keeps an exact value exact while it is small enough, else turns it
    /// approximate or reports an overflow.
    pub fn exact(r: Rational) -> Result<Self> {
        if r.bits() <= MAX_BITS {
            Ok(Self::Exact(r))
        } else {
            Self::approx(r.to_f64())
        }
    }

    /// The value as a double.
    pub fn to_f64(&self) -> f64 {
        match self {
            Self::Exact(r) => r.to_f64(),
            Self::Approx(v) => *v,
        }
    }

    /// Exact value, if it is one.
    pub fn as_exact(&self) -> Option<&Rational> {
        match self {
            Self::Exact(r) => Some(r),
            Self::Approx(_) => None,
        }
    }

    /// Whether the value is exact.
    pub fn is_exact(&self) -> bool {
        matches!(self, Self::Exact(_))
    }

    /// Zero?
    pub fn is_zero(&self) -> bool {
        match self {
            Self::Exact(r) => r.is_zero(),
            Self::Approx(v) => *v == 0.0,
        }
    }

    /// Below zero?
    pub fn is_negative(&self) -> bool {
        match self {
            Self::Exact(r) => r.is_negative(),
            Self::Approx(v) => *v < 0.0,
        }
    }

    /// The value as an exact rational: exact values as they are,
    /// approximate ones with the exact value of their double.
    pub fn to_rational(&self) -> Option<Rational> {
        match self {
            Self::Exact(r) => Some(r.clone()),
            Self::Approx(v) => Rational::from_f64(*v),
        }
    }

    /// Sum.
    pub fn add(&self, o: &Self) -> Result<Self> {
        match (self, o) {
            (Self::Exact(a), Self::Exact(b)) => Self::exact(a.add(b)),
            _ => Self::approx(self.to_f64() + o.to_f64()),
        }
    }

    /// Difference.
    pub fn sub(&self, o: &Self) -> Result<Self> {
        self.add(&o.neg())
    }

    /// Product.
    pub fn mul(&self, o: &Self) -> Result<Self> {
        match (self, o) {
            (Self::Exact(a), Self::Exact(b)) => Self::exact(a.mul(b)),
            _ => Self::approx(self.to_f64() * o.to_f64()),
        }
    }

    /// Quotient.
    pub fn div(&self, o: &Self) -> Result<Self> {
        if o.is_zero() {
            return Err(CalcError::DivisionByZero);
        }
        match (self, o) {
            (Self::Exact(a), Self::Exact(b)) => Self::exact(a.div(b)?),
            _ => Self::approx(self.to_f64() / o.to_f64()),
        }
    }

    /// Remainder with the sign of the divisor (`-7 mod 3 = 2`), the
    /// mathematical convention.
    pub fn modulo(&self, o: &Self) -> Result<Self> {
        if o.is_zero() {
            return Err(CalcError::DivisionByZero);
        }
        match (self, o) {
            (Self::Exact(a), Self::Exact(b)) => {
                let q = a.div(b)?.floor();
                Self::exact(a.sub(&b.mul(&Rational::from_int(q))))
            }
            _ => {
                let (a, b) = (self.to_f64(), o.to_f64());
                Self::approx(a - b * (a / b).floor())
            }
        }
    }

    /// Negation.
    pub fn neg(&self) -> Self {
        match self {
            Self::Exact(r) => Self::Exact(r.neg()),
            Self::Approx(v) => Self::Approx(-v),
        }
    }

    /// Absolute value.
    pub fn abs(&self) -> Self {
        match self {
            Self::Exact(r) => Self::Exact(r.abs()),
            Self::Approx(v) => Self::Approx(v.abs()),
        }
    }

    /// `self ^ e`. Exact for exact bases with integer exponents, and for
    /// rational exponents `p/q` whose root is exact (`4^0.5 = 2`,
    /// `(-8)^(1/3) = -2`). A negative base needs an exponent with an odd
    /// denominator.
    pub fn pow(&self, e: &Self) -> Result<Self> {
        if let (Self::Exact(b), Self::Exact(x)) = (self, e) {
            if x.is_integer() {
                if let Some(n) = x.numer().to_i64() {
                    if let Some(r) = b.pow_int(n)? {
                        return Self::exact(r);
                    }
                }
            } else if let (Some(p), Some(q)) = (x.numer().to_i64(), x.denom().to_u32()) {
                if q <= 64 {
                    let neg = b.is_negative();
                    if neg && q % 2 == 0 {
                        return Err(CalcError::Domain("even root of a negative number"));
                    }
                    if let Some(root) = b.abs().exact_root(q) {
                        let root = if neg { root.neg() } else { root };
                        if let Some(r) = root.pow_int(p)? {
                            return Self::exact(r);
                        }
                    }
                }
            }
        }
        let (b, x) = (self.to_f64(), e.to_f64());
        if b == 0.0 && x < 0.0 {
            return Err(CalcError::DivisionByZero);
        }
        if b < 0.0 && x.fract() != 0.0 {
            // A real result exists only for an odd denominator, which an
            // exact exponent can tell; a rounded one cannot.
            if let Self::Exact(xr) = e {
                if xr.denom().is_odd() {
                    let mag = (-b).powf(x);
                    let odd_num = xr.numer().is_odd();
                    return Self::approx(if odd_num { -mag } else { mag });
                }
            }
            return Err(CalcError::Domain("power of a negative number"));
        }
        Self::approx(b.powf(x))
    }

    /// Compares two values.
    pub fn compare(&self, o: &Self) -> Ordering {
        match (self, o) {
            (Self::Exact(a), Self::Exact(b)) => a.cmp(b),
            _ => self
                .to_f64()
                .partial_cmp(&o.to_f64())
                .unwrap_or(Ordering::Equal),
        }
    }

    /// The value as an integer if it is a whole number that fits.
    pub fn to_i64(&self) -> Option<i64> {
        match self {
            Self::Exact(r) if r.is_integer() => r.numer().to_i64(),
            Self::Approx(v) if v.fract() == 0.0 && v.abs() < 9.0e15 => Some(*v as i64),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(n: i64, d: i64) -> Rational {
        Rational::new(BigInt::from(n), BigInt::from(d)).unwrap_or_else(|e| panic!("{e}"))
    }

    fn exact(n: i64, d: i64) -> Number {
        Number::Exact(q(n, d))
    }

    #[test]
    fn reduces_and_normalizes_sign() {
        let r = q(6, -4);
        assert_eq!(r.numer(), &BigInt::from(-3));
        assert_eq!(r.denom(), &BigInt::from(2));
        assert_eq!(
            Rational::new(BigInt::from(1), BigInt::from(0)),
            Err(CalcError::DivisionByZero)
        );
    }

    #[test]
    fn exact_decimal_arithmetic() {
        let a = Rational::from_decimal(BigInt::from(1), -1).unwrap_or_else(|e| panic!("{e}"));
        let b = Rational::from_decimal(BigInt::from(2), -1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(a.add(&b), q(3, 10));
        assert_eq!(q(1, 3).mul(&q(3, 1)), q(1, 1));
        assert_eq!(q(1, 2).sub(&q(1, 3)), q(1, 6));
        assert_eq!(q(1, 2).div(&q(1, 4)), Ok(q(2, 1)));
        assert_eq!(q(1, 2).div(&q(0, 1)), Err(CalcError::DivisionByZero));
    }

    #[test]
    fn rounding_rules() {
        assert_eq!(q(5, 2).round(), BigInt::from(3));
        assert_eq!(q(-5, 2).round(), BigInt::from(-3));
        assert_eq!(q(7, 3).round(), BigInt::from(2));
        assert_eq!(q(-7, 2).floor(), BigInt::from(-4));
        assert_eq!(q(-7, 2).ceil(), BigInt::from(-3));
        assert_eq!(q(-7, 2).trunc(), BigInt::from(-3));
        assert_eq!(q(7, 2).ceil(), BigInt::from(4));
    }

    #[test]
    fn floats_round_trip() {
        for v in [0.1, -2.5, 1e300, 5e-324, 123456.789, -0.0] {
            let r = Rational::from_f64(v).unwrap_or_else(|| panic!("from {v}"));
            assert_eq!(r.to_f64(), v, "{v}");
        }
        assert_eq!(q(1, 3).to_f64(), 1.0 / 3.0);
        assert_eq!(q(2, 3).to_f64(), 2.0 / 3.0);
        assert!(Rational::from_f64(f64::NAN).is_none());
        let huge = Rational::from_int(BigInt::from(1) << 2000usize);
        assert_eq!(huge.to_f64(), f64::INFINITY);
        let tiny = Rational::reduced(BigInt::from(1), BigInt::from(1) << 2000usize);
        assert_eq!(tiny.to_f64(), 0.0);
    }

    #[test]
    fn log10_floor() {
        assert_eq!(q(1, 1).floor_log10(), 0);
        assert_eq!(q(999, 1).floor_log10(), 2);
        assert_eq!(q(1000, 1).floor_log10(), 3);
        assert_eq!(q(1, 1000).floor_log10(), -3);
        assert_eq!(q(-1, 1001).floor_log10(), -4);
        assert_eq!(q(1, 3).floor_log10(), -1);
    }

    #[test]
    fn powers() {
        assert_eq!(exact(2, 1).pow(&exact(10, 1)), Ok(exact(1024, 1)));
        assert_eq!(exact(2, 1).pow(&exact(-2, 1)), Ok(exact(1, 4)));
        assert_eq!(exact(4, 1).pow(&exact(1, 2)), Ok(exact(2, 1)));
        assert_eq!(exact(-8, 1).pow(&exact(1, 3)), Ok(exact(-2, 1)));
        assert_eq!(exact(-8, 1).pow(&exact(2, 3)), Ok(exact(4, 1)));
        assert_eq!(exact(9, 4).pow(&exact(3, 2)), Ok(exact(27, 8)));
        assert!(matches!(
            exact(-4, 1).pow(&exact(1, 2)),
            Err(CalcError::Domain(_))
        ));
        assert_eq!(
            exact(0, 1).pow(&exact(-1, 1)),
            Err(CalcError::DivisionByZero)
        );
        assert_eq!(exact(0, 1).pow(&exact(0, 1)), Ok(exact(1, 1)));
        assert_eq!(exact(-1, 1).pow(&exact(1_000_000_001, 1)), Ok(exact(-1, 1)));
        let p = exact(2, 1).pow(&exact(1, 2));
        assert!(matches!(p, Ok(Number::Approx(v)) if (v - 2f64.sqrt()).abs() < 1e-15));
        // Too big for exact, still fine as a double.
        assert!(matches!(
            exact(10, 1).pow(&exact(300, 1)),
            Ok(Number::Exact(_))
        ));
        assert!(matches!(
            exact(3, 1).pow(&exact(30000, 1)),
            Err(CalcError::Overflow)
        ));
        assert!(matches!(
            exact(3, 2).pow(&exact(2, 7)),
            Ok(Number::Approx(_))
        ));
        assert!(matches!(exact(-3, 2).pow(&exact(1, 7)), Ok(Number::Approx(v)) if v < 0.0));
    }

    #[test]
    fn modulo_sign() {
        assert_eq!(exact(-7, 1).modulo(&exact(3, 1)), Ok(exact(2, 1)));
        assert_eq!(exact(7, 1).modulo(&exact(-3, 1)), Ok(exact(-2, 1)));
        assert_eq!(exact(7, 2).modulo(&exact(1, 1)), Ok(exact(1, 2)));
        assert_eq!(
            exact(1, 1).modulo(&exact(0, 1)),
            Err(CalcError::DivisionByZero)
        );
    }

    #[test]
    fn mixed_turns_approximate() {
        let a = Number::Approx(0.5);
        assert!(matches!(a.add(&exact(1, 2)), Ok(Number::Approx(v)) if v == 1.0));
        assert_eq!(
            Number::approx(f64::NAN).map(|_| ()),
            Err(CalcError::Domain("result is undefined"))
        );
        assert_eq!(Number::approx(f64::INFINITY), Err(CalcError::Overflow));
        assert_eq!(exact(5, 1).to_i64(), Some(5));
        assert_eq!(exact(5, 2).to_i64(), None);
    }
}
