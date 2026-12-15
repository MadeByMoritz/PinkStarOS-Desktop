// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Evaluation in scientific mode.
//!
//! # Percent
//!
//! `%` follows the pocket calculator convention:
//!
//! - `a + b%` is `a + a·b/100` (add b percent of a), `a − b%` likewise,
//! - `a × b%` is `a·b/100`, `a ÷ b%` is `a/(b/100)`,
//! - `b%` on its own is `b/100`.
//!
//! The special rule for `+` and `−` applies only when the right operand is
//! the percentage itself: in `a + b% × c` the percentage is just `b/100`.

use std::cmp::Ordering;

use num_bigint::BigInt;
use num_integer::Integer;
use num_traits::{One, ToPrimitive};

use crate::{
    error::{CalcError, Result},
    lexer::Op,
    number::{pow10, Number, Rational},
    parser::Expr,
};

/// Unit of angles for trigonometric functions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AngleUnit {
    /// Degrees, full circle 360.
    #[default]
    Degrees,
    /// Radians, full circle 2π.
    Radians,
    /// Gradians (gon), full circle 400.
    Gradians,
}

/// What evaluation needs besides the expression.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// Angle unit.
    pub angle: AngleUnit,
    /// Value of `ans`.
    pub ans: Number,
}

const FUNCTIONS: &[&str] = &[
    "sqrt", "cbrt", "root", "sin", "cos", "tan", "asin", "acos", "atan", "arcsin", "arccos",
    "arctan", "sinh", "cosh", "tanh", "ln", "log", "lg", "log2", "lb", "exp", "abs", "round",
    "floor", "ceil", "trunc", "frac",
];

/// Whether `name` is a function (as opposed to a constant).
pub fn is_function(name: &str) -> bool {
    FUNCTIONS.contains(&name)
}

/// Names of all functions, for completion in a UI.
pub fn function_names() -> &'static [&'static str] {
    FUNCTIONS
}

fn domain(what: &'static str) -> CalcError {
    CalcError::Domain(what)
}

/// Largest factorial computed exactly; 3249! is the first to exceed
/// [`crate::number::MAX_BITS`] anyway.
const MAX_FACTORIAL: u64 = 3248;

/// Evaluates a scientific expression.
pub fn eval(e: &Expr, ctx: &Context) -> Result<Number> {
    match e {
        Expr::Num(n) => Ok(n.clone()),
        Expr::Int(v) => Ok(Number::Exact(Rational::from_int(BigInt::from(*v)))),
        Expr::Name(name) => constant(name, ctx),
        Expr::Neg(a) => Ok(eval(a, ctx)?.neg()),
        Expr::Not(_) => Err(CalcError::Syntax {
            position: 0,
            message: "bit operations need programmer mode",
        }),
        Expr::Percent(a) => eval(a, ctx)?.div(&Number::from(100)),
        Expr::Factorial(a) => factorial(&eval(a, ctx)?),
        Expr::Bin(op, a, b) => {
            let lhs = eval(a, ctx)?;
            if let (Op::Add | Op::Sub, Expr::Percent(p)) = (op, b.as_ref()) {
                let share = lhs.mul(&eval(p, ctx)?)?.div(&Number::from(100))?;
                return if *op == Op::Add {
                    lhs.add(&share)
                } else {
                    lhs.sub(&share)
                };
            }
            let rhs = eval(b, ctx)?;
            match op {
                Op::Add => lhs.add(&rhs),
                Op::Sub => lhs.sub(&rhs),
                Op::Mul => lhs.mul(&rhs),
                Op::Div => lhs.div(&rhs),
                Op::Mod => lhs.modulo(&rhs),
                Op::Pow => lhs.pow(&rhs),
                _ => Err(CalcError::Syntax {
                    position: 0,
                    message: "bit operations need programmer mode",
                }),
            }
        }
        Expr::Call(name, args) => {
            let values = args
                .iter()
                .map(|a| eval(a, ctx))
                .collect::<Result<Vec<_>>>()?;
            call(name, &values, ctx.angle)
        }
    }
}

fn constant(name: &str, ctx: &Context) -> Result<Number> {
    match name {
        "pi" => Ok(Number::Approx(std::f64::consts::PI)),
        "e" => Ok(Number::Approx(std::f64::consts::E)),
        "ans" => Ok(ctx.ans.clone()),
        _ => Err(CalcError::UnknownName(name.to_owned())),
    }
}

fn factorial(n: &Number) -> Result<Number> {
    let k = match n {
        Number::Exact(r) if r.is_integer() && !r.is_negative() => r.numer().to_u64(),
        Number::Approx(v) if *v >= 0.0 && v.fract() == 0.0 => Some(*v as u64),
        _ => return Err(CalcError::FactorialArgument),
    };
    let k = k.ok_or(CalcError::Overflow)?;
    if k > MAX_FACTORIAL {
        return Err(CalcError::Overflow);
    }
    let mut acc = BigInt::one();
    for i in 2..=k {
        acc *= i;
    }
    Number::exact(Rational::from_int(acc))
}

fn arity(name: &'static str, args: &[Number], min: usize, max: usize) -> Result<()> {
    if args.len() < min || args.len() > max {
        let expected = match (min, max) {
            (1, 1) => "one argument",
            (2, 2) => "two arguments",
            _ => "one or two arguments",
        };
        return Err(CalcError::ArgumentCount {
            function: name,
            expected,
        });
    }
    Ok(())
}

fn static_name(name: &str) -> &'static str {
    FUNCTIONS
        .iter()
        .find(|f| **f == name)
        .copied()
        .unwrap_or("function")
}

fn call(name: &str, args: &[Number], unit: AngleUnit) -> Result<Number> {
    let fname = static_name(name);
    match name {
        "round" | "log" => arity(fname, args, 1, 2)?,
        "root" => arity(fname, args, 2, 2)?,
        _ => arity(fname, args, 1, 1)?,
    }
    let x = &args[0];
    match name {
        "sqrt" => nth_root(x, 2),
        "cbrt" => nth_root(x, 3),
        "root" => {
            let n = args[1]
                .to_i64()
                .filter(|n| *n >= 1)
                .ok_or(domain("root degree must be a positive integer"))?;
            nth_root(
                x,
                u32::try_from(n).map_err(|_| domain("root degree too large"))?,
            )
        }
        "sin" | "cos" | "tan" => trig(name, x, unit),
        "asin" | "arcsin" => inverse_trig(Inverse::Asin, x, unit),
        "acos" | "arccos" => inverse_trig(Inverse::Acos, x, unit),
        "atan" | "arctan" => inverse_trig(Inverse::Atan, x, unit),
        "sinh" => Number::approx(x.to_f64().sinh()),
        "cosh" => Number::approx(x.to_f64().cosh()),
        "tanh" => Number::approx(x.to_f64().tanh()),
        "ln" => logarithm(x, None),
        "log" | "lg" => match args.get(1) {
            Some(base) => logarithm(x, Some(base)),
            None => logarithm(x, Some(&Number::from(10))),
        },
        "log2" | "lb" => logarithm(x, Some(&Number::from(2))),
        "exp" => {
            if x.is_zero() {
                Ok(Number::from(1))
            } else {
                Number::approx(x.to_f64().exp())
            }
        }
        "abs" => Ok(x.abs()),
        "round" => {
            let digits = match args.get(1) {
                Some(d) => d.to_i64().ok_or(domain("digits must be an integer"))?,
                None => 0,
            };
            round_digits(x, digits)
        }
        "floor" => integer_part(x, Rational::floor),
        "ceil" => integer_part(x, Rational::ceil),
        "trunc" => integer_part(x, Rational::trunc),
        "frac" => {
            let r = x.to_rational().ok_or(CalcError::Overflow)?;
            let rest = r.sub(&Rational::from_int(r.trunc()));
            Ok(if x.is_exact() {
                Number::Exact(rest)
            } else {
                Number::approx(rest.to_f64())?
            })
        }
        _ => Err(CalcError::UnknownName(name.to_owned())),
    }
}

fn nth_root(x: &Number, n: u32) -> Result<Number> {
    let neg = x.is_negative();
    if neg && n.is_multiple_of(2) {
        return Err(domain("even root of a negative number"));
    }
    if let Number::Exact(r) = x {
        if let Some(root) = r.abs().exact_root(n) {
            return Ok(Number::Exact(if neg { root.neg() } else { root }));
        }
    }
    let mag = if n == 2 {
        x.to_f64().abs().sqrt()
    } else if n == 3 {
        x.to_f64().abs().cbrt()
    } else {
        x.to_f64().abs().powf(1.0 / f64::from(n))
    };
    Number::approx(if neg { -mag } else { mag })
}

fn integer_part(x: &Number, f: fn(&Rational) -> BigInt) -> Result<Number> {
    let r = x.to_rational().ok_or(CalcError::Overflow)?;
    Number::exact(Rational::from_int(f(&r)))
}

/// Rounds to `digits` decimal places, halves away from zero. Rounding an
/// approximate value gives the exact decimal, so `round(π; 2)` is exactly
/// 3.14.
pub fn round_digits(x: &Number, digits: i64) -> Result<Number> {
    if digits.unsigned_abs() > 1000 {
        return Err(domain("too many digits"));
    }
    let r = x.to_rational().ok_or(CalcError::Overflow)?;
    let scale = Rational::from_int(pow10(digits.unsigned_abs()));
    let scaled = if digits >= 0 {
        r.mul(&scale)
    } else {
        r.div(&scale)?
    };
    let rounded = Rational::from_int(scaled.round());
    Number::exact(if digits >= 0 {
        rounded.div(&scale)?
    } else {
        rounded.mul(&scale)
    })
}

fn logarithm(x: &Number, base: Option<&Number>) -> Result<Number> {
    if x.is_negative() || x.is_zero() {
        return Err(domain("logarithm of zero or a negative number"));
    }
    if let Some(b) = base {
        if b.is_negative() || b.is_zero() || b.compare(&Number::from(1)) == Ordering::Equal {
            return Err(domain("logarithm base must be positive and not 1"));
        }
        if let (Number::Exact(xr), Number::Exact(br)) = (x, b) {
            if let Some(k) = exact_log(xr, br) {
                return Ok(Number::from(k));
            }
        }
        return Number::approx(x.to_f64().ln() / b.to_f64().ln());
    }
    if x.compare(&Number::from(1)) == Ordering::Equal {
        return Ok(Number::zero());
    }
    Number::approx(x.to_f64().ln())
}

/// `k` with `base^k == x` for integer `k`, if there is one: the
/// candidate comes from floating point logarithms, one exact power checks
/// it.
fn exact_log(x: &Rational, base: &Rational) -> Option<i64> {
    let lb = ln_approx(base);
    if lb == 0.0 || !lb.is_finite() {
        return None;
    }
    let ratio = ln_approx(x) / lb;
    let k = ratio.round();
    if !k.is_finite() || (ratio - k).abs() > 1e-6 || k.abs() > crate::number::MAX_BITS as f64 {
        return None;
    }
    let k = k as i64;
    match base.pow_int(k) {
        Ok(Some(p)) if p == *x => Some(k),
        _ => None,
    }
}

/// Natural logarithm of a positive rational of any size, from the top
/// bits of numerator and denominator.
fn ln_approx(r: &Rational) -> f64 {
    fn log2_int(v: &BigInt) -> f64 {
        let bits = v.bits();
        if bits <= 1000 {
            return v.to_f64().map_or(f64::NAN, f64::log2);
        }
        let shift = bits - 64;
        let top = (v >> shift as usize).to_f64().unwrap_or(f64::NAN);
        top.log2() + shift as f64
    }
    (log2_int(r.numer()) - log2_int(r.denom())) * std::f64::consts::LN_2
}

/// Converts an exact angle to degrees, if the unit allows exact values.
fn exact_degrees(x: &Number, unit: AngleUnit) -> Option<Rational> {
    let r = x.as_exact()?;
    match unit {
        AngleUnit::Degrees => Some(r.clone()),
        AngleUnit::Gradians => Some(
            r.mul(&Rational::from_int(9))
                .div(&Rational::from_int(10))
                .ok()?,
        ),
        AngleUnit::Radians => r.is_zero().then(Rational::zero),
    }
}

fn to_radians(x: f64, unit: AngleUnit) -> f64 {
    match unit {
        AngleUnit::Degrees => x.to_radians(),
        AngleUnit::Radians => x,
        AngleUnit::Gradians => x * std::f64::consts::PI / 200.0,
    }
}

fn from_radians(x: f64, unit: AngleUnit) -> f64 {
    match unit {
        AngleUnit::Degrees => x.to_degrees(),
        AngleUnit::Radians => x,
        AngleUnit::Gradians => x * 200.0 / std::f64::consts::PI,
    }
}

/// Exact sine of a whole-degree angle that is a multiple of 30 or 90.
fn exact_sin_degrees(deg: &Rational) -> Option<Rational> {
    if !deg.is_integer() {
        return None;
    }
    let d = deg.numer().mod_floor(&BigInt::from(360)).to_i64()?;
    let half = |s: i64| Rational::new(BigInt::from(s), BigInt::from(2)).ok();
    match d {
        0 | 180 => Some(Rational::zero()),
        90 => Some(Rational::from_int(1)),
        270 => Some(Rational::from_int(-1)),
        30 | 150 => half(1),
        210 | 330 => half(-1),
        _ => None,
    }
}

/// Floating point sine and cosine carry an absolute error of about one
/// unit in the last place of the reduced argument. Results below that
/// bound are noise from π not being representable and are shown as 0.
fn snap(v: f64, rad: f64) -> f64 {
    if v.abs() <= 4.0 * f64::EPSILON * rad.abs().max(1.0) {
        0.0
    } else {
        v
    }
}

fn trig(name: &str, x: &Number, unit: AngleUnit) -> Result<Number> {
    if let Some(deg) = exact_degrees(x, unit) {
        let ninety = Rational::from_int(90);
        let sin = exact_sin_degrees(&deg);
        let cos = exact_sin_degrees(&deg.add(&ninety));
        match name {
            "sin" => {
                if let Some(s) = sin {
                    return Ok(Number::Exact(s));
                }
            }
            "cos" => {
                if let Some(c) = cos {
                    return Ok(Number::Exact(c));
                }
            }
            _ => {
                if let Some(c) = &cos {
                    if c.is_zero() {
                        return Err(domain("tangent of a right angle"));
                    }
                }
                if deg.is_integer() {
                    let d = deg.numer().mod_floor(&BigInt::from(180)).to_i64();
                    match d {
                        Some(0) => return Ok(Number::zero()),
                        Some(45) => return Ok(Number::from(1)),
                        Some(135) => return Ok(Number::from(-1)),
                        _ => {}
                    }
                }
            }
        }
    }
    let rad = to_radians(x.to_f64(), unit);
    match name {
        "sin" => Number::approx(snap(rad.sin(), rad)),
        "cos" => Number::approx(snap(rad.cos(), rad)),
        _ => {
            let c = snap(rad.cos(), rad);
            if c == 0.0 {
                return Err(domain("tangent of a right angle"));
            }
            Number::approx(snap(rad.sin(), rad) / c)
        }
    }
}

#[derive(Clone, Copy)]
enum Inverse {
    Asin,
    Acos,
    Atan,
}

fn inverse_trig(f: Inverse, x: &Number, unit: AngleUnit) -> Result<Number> {
    let v = x.to_f64();
    if !matches!(f, Inverse::Atan) && !(-1.0..=1.0).contains(&v) {
        return Err(domain("argument outside -1 to 1"));
    }
    // Exact results for the values a user types from the unit circle.
    if let Number::Exact(r) = x {
        let twice = r.mul(&Rational::from_int(2));
        let key = if twice.is_integer() {
            twice.numer().to_i64()
        } else {
            None
        };
        let deg = match (f, key) {
            (Inverse::Asin, Some(k)) if k.abs() <= 2 => {
                Some([-90, -30, 0, 30, 90][(k + 2) as usize])
            }
            (Inverse::Acos, Some(k)) if k.abs() <= 2 => {
                Some([180, 120, 90, 60, 0][(k + 2) as usize])
            }
            (Inverse::Atan, Some(0)) => Some(0),
            (Inverse::Atan, Some(2)) => Some(45),
            (Inverse::Atan, Some(-2)) => Some(-45),
            _ => None,
        };
        if let Some(d) = deg {
            let d = Rational::from_int(d);
            match unit {
                AngleUnit::Degrees => return Ok(Number::Exact(d)),
                AngleUnit::Gradians => {
                    return Ok(Number::Exact(
                        d.mul(&Rational::from_int(10)).div(&Rational::from_int(9))?,
                    ))
                }
                AngleUnit::Radians if d.is_zero() => return Ok(Number::zero()),
                AngleUnit::Radians => {}
            }
        }
    }
    let rad = match f {
        Inverse::Asin => v.asin(),
        Inverse::Acos => v.acos(),
        Inverse::Atan => v.atan(),
    };
    Number::approx(from_radians(rad, unit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer::tokenize, lexer::LexMode, parser::parse};

    fn ev(s: &str, unit: AngleUnit) -> Result<Number> {
        let toks = tokenize(s, LexMode::Scientific)?;
        let e = parse(&toks)?;
        eval(
            &e,
            &Context {
                angle: unit,
                ans: Number::from(7),
            },
        )
    }

    fn deg(s: &str) -> Result<Number> {
        ev(s, AngleUnit::Degrees)
    }

    fn exact_str(n: &Result<Number>) -> String {
        match n {
            Ok(Number::Exact(r)) => format!("{}/{}", r.numer(), r.denom()),
            Ok(Number::Approx(v)) => format!("~{v}"),
            Err(e) => format!("error: {e}"),
        }
    }

    fn approx(n: &Result<Number>, want: f64) -> bool {
        matches!(n, Ok(v) if (v.to_f64() - want).abs() <= 1e-12 * want.abs().max(1.0))
    }

    #[test]
    fn exact_basics() {
        assert_eq!(exact_str(&deg("0.1 + 0.2")), "3/10");
        assert_eq!(exact_str(&deg("1/3*3")), "1/1");
        assert_eq!(exact_str(&deg("1 - 0.9")), "1/10");
        assert_eq!(exact_str(&deg("1,5 * 2")), "3/1");
        assert_eq!(exact_str(&deg("2^10")), "1024/1");
        assert_eq!(exact_str(&deg("(1+2)*3 - 4/2")), "7/1");
        assert_eq!(exact_str(&deg("-2^2")), "-4/1");
        assert_eq!(exact_str(&deg("(-2)^2")), "4/1");
        assert_eq!(exact_str(&deg("2^-2")), "1/4");
        assert_eq!(exact_str(&deg("10 mod 4")), "2/1");
        assert_eq!(exact_str(&deg("ans * 2")), "14/1");
        assert_eq!(deg("1/0"), Err(CalcError::DivisionByZero));
        assert_eq!(deg("5 mod 0"), Err(CalcError::DivisionByZero));
        assert_eq!(deg("foo"), Err(CalcError::UnknownName("foo".into())));
    }

    #[test]
    fn percent_semantics() {
        assert_eq!(exact_str(&deg("200 + 10%")), "220/1");
        assert_eq!(exact_str(&deg("200 - 10%")), "180/1");
        assert_eq!(exact_str(&deg("200 * 10%")), "20/1");
        assert_eq!(exact_str(&deg("200 / 10%")), "2000/1");
        assert_eq!(exact_str(&deg("50%")), "1/2");
        assert_eq!(exact_str(&deg("100 + 10% * 2")), "501/5");
        assert_eq!(exact_str(&deg("(100 + 20) - 50%")), "60/1");
    }

    #[test]
    fn factorials() {
        assert_eq!(exact_str(&deg("5!")), "120/1");
        assert_eq!(exact_str(&deg("0!")), "1/1");
        assert_eq!(exact_str(&deg("3!!")), "720/1");
        assert_eq!(deg("2.5!"), Err(CalcError::FactorialArgument));
        assert_eq!(deg("(-1)!"), Err(CalcError::FactorialArgument));
        assert_eq!(deg("5000!"), Err(CalcError::Overflow));
        assert!(matches!(deg("1000!"), Ok(Number::Exact(_))));
    }

    #[test]
    fn roots_and_logs() {
        assert_eq!(exact_str(&deg("sqrt(16)")), "4/1");
        assert_eq!(exact_str(&deg("√0,25")), "1/2");
        assert_eq!(exact_str(&deg("cbrt(-27)")), "-3/1");
        assert_eq!(exact_str(&deg("root(32; 5)")), "2/1");
        assert!(approx(&deg("sqrt 2"), 2f64.sqrt()));
        assert!(matches!(deg("sqrt(-1)"), Err(CalcError::Domain(_))));
        assert!(matches!(deg("root(-16; 4)"), Err(CalcError::Domain(_))));
        assert!(matches!(deg("root(8; 0)"), Err(CalcError::Domain(_))));
        assert_eq!(exact_str(&deg("log(1000)")), "3/1");
        assert_eq!(exact_str(&deg("log(0.01)")), "-2/1");
        assert_eq!(exact_str(&deg("log(8; 2)")), "3/1");
        assert_eq!(exact_str(&deg("lb(1/8)")), "-3/1");
        assert_eq!(exact_str(&deg("ln(1)")), "0/1");
        assert!(approx(&deg("ln(e)"), 1.0));
        assert!(approx(&deg("log(2)"), 2f64.log10()));
        assert!(approx(&deg("log(10; 3)"), 10f64.ln() / 3f64.ln()));
        assert!(matches!(deg("ln(0)"), Err(CalcError::Domain(_))));
        assert!(matches!(deg("log(5; 1)"), Err(CalcError::Domain(_))));
        assert_eq!(exact_str(&deg("exp(0)")), "1/1");
        assert!(approx(&deg("exp(1)"), std::f64::consts::E));
    }

    #[test]
    fn trigonometry_degrees() {
        assert_eq!(exact_str(&deg("sin(30)")), "1/2");
        assert_eq!(exact_str(&deg("sin(180)")), "0/1");
        assert_eq!(exact_str(&deg("cos(60)")), "1/2");
        assert_eq!(exact_str(&deg("cos(-240)")), "-1/2");
        assert_eq!(exact_str(&deg("tan(45)")), "1/1");
        assert_eq!(exact_str(&deg("tan(-45)")), "-1/1");
        assert_eq!(exact_str(&deg("tan(720)")), "0/1");
        assert!(matches!(deg("tan(90)"), Err(CalcError::Domain(_))));
        assert!(matches!(deg("tan(270)"), Err(CalcError::Domain(_))));
        assert!(approx(&deg("sin(45)"), 0.5f64.sqrt()));
        assert!(approx(&deg("sin(1)"), 1f64.to_radians().sin()));
        assert_eq!(exact_str(&deg("asin(0.5)")), "30/1");
        assert_eq!(exact_str(&deg("acos(-1)")), "180/1");
        assert_eq!(exact_str(&deg("atan(1)")), "45/1");
        assert!(approx(&deg("atan(2)"), 2f64.atan().to_degrees()));
        assert!(matches!(deg("asin(2)"), Err(CalcError::Domain(_))));
    }

    #[test]
    fn trigonometry_radians_and_gradians() {
        let rad = |s: &str| ev(s, AngleUnit::Radians);
        let gon = |s: &str| ev(s, AngleUnit::Gradians);
        assert_eq!(exact_str(&rad("sin(pi)")), "~0");
        assert_eq!(exact_str(&rad("sin(0)")), "0/1");
        assert!(approx(&rad("cos(pi)"), -1.0));
        assert!(approx(&rad("sin(1)"), 1f64.sin()));
        assert!(matches!(rad("tan(pi/2)"), Err(CalcError::Domain(_))));
        assert!(approx(&rad("asin(1)"), std::f64::consts::FRAC_PI_2));
        assert_eq!(exact_str(&gon("sin(100)")), "1/1");
        assert_eq!(exact_str(&gon("cos(200)")), "-1/1");
        assert_eq!(exact_str(&gon("asin(1)")), "100/1");
        assert!(approx(&gon("asin(0.5)"), 100.0 / 3.0));
    }

    #[test]
    fn rounding_functions() {
        assert_eq!(exact_str(&deg("round(2.5)")), "3/1");
        assert_eq!(exact_str(&deg("round(-2.5)")), "-3/1");
        assert_eq!(exact_str(&deg("round(pi; 2)")), "157/50");
        assert_eq!(exact_str(&deg("round(1234; -2)")), "1200/1");
        assert_eq!(exact_str(&deg("floor(-1.5)")), "-2/1");
        assert_eq!(exact_str(&deg("ceil(1.2)")), "2/1");
        assert_eq!(exact_str(&deg("trunc(-1.7)")), "-1/1");
        assert_eq!(exact_str(&deg("frac(-1.75)")), "-3/4");
        assert_eq!(exact_str(&deg("abs(-3)")), "3/1");
        assert!(matches!(
            deg("round(1; 2; 3)"),
            Err(CalcError::ArgumentCount {
                function: "round",
                ..
            })
        ));
        assert!(matches!(
            deg("root(8)"),
            Err(CalcError::ArgumentCount {
                function: "root",
                ..
            })
        ));
    }

    #[test]
    fn constants_and_implicit() {
        assert!(approx(&deg("2pi"), 2.0 * std::f64::consts::PI));
        assert!(approx(&deg("2π"), 2.0 * std::f64::consts::PI));
        assert!(approx(&deg("e^2"), std::f64::consts::E.powi(2)));
        assert!(approx(&deg("sinh(1)"), 1f64.sinh()));
        assert!(matches!(deg("10^400"), Ok(Number::Exact(_))));
        assert_eq!(deg("2.5^100000"), Err(CalcError::Overflow));
    }
}
