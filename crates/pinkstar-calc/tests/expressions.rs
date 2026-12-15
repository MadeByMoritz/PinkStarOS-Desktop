// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Whole expressions through the public API: parse, evaluate, format.

use std::time::{Duration, Instant};

use pinkstar_calc::{AngleUnit, CalcError, Calculator, FormatOptions, Settings, Value};

fn calc(input: &str) -> String {
    let mut c = Calculator::default();
    match c.evaluate(input) {
        Ok(v) => c.format(&v),
        Err(e) => format!("error: {e}"),
    }
}

fn err(input: &str) -> CalcError {
    let mut c = Calculator::default();
    match c.evaluate(input) {
        Ok(v) => panic!("{input} gave {}", c.format(&v)),
        Err(e) => e,
    }
}

#[test]
fn table() {
    let cases = [
        ("0.1 + 0.2", "0,3"),
        ("0,1 + 0,2", "0,3"),
        ("1 - 0.9", "0,1"),
        ("3 * 1.1", "3,3"),
        ("1 / 3", "0,333333333333333"),
        ("2 / 3", "0,666666666666667"),
        ("1/3 + 1/3 + 1/3", "1"),
        ("10 / 4", "2,5"),
        ("2 + 3 * 4", "14"),
        ("(2 + 3) * 4", "20"),
        ("2 ^ 3 ^ 2", "512"),
        ("-3^2", "-9"),
        ("(-3)^2", "9"),
        ("2^0.5 * 2^0.5", "2"),
        ("sqrt(2)^2", "2"),
        ("4^0.5", "2"),
        ("27^(1/3)", "3"),
        ("2^64", "18.446.744.073.709.551.616"),
        ("2^100", "1,26765060022823e30"),
        ("1e-12 * 3", "3e-12"),
        ("1.5e3", "1.500"),
        ("123456789 * 987654321", "121.932.631.112.635.269"),
        ("0.000001 * 0.000001", "1e-12"),
        ("100 + 15%", "115"),
        ("80 - 25%", "60"),
        ("40 * 25%", "10"),
        ("10 / 50%", "20"),
        ("20!", "2.432.902.008.176.640.000"),
        ("sin(30) + cos(60)", "1"),
        ("tan(45)", "1"),
        ("asin(1)", "90"),
        ("sin(45)^2", "0,5"),
        ("ln(e^3)", "3"),
        ("log(1e6)", "6"),
        ("exp(ln(5))", "5"),
        ("abs(-7,5)", "7,5"),
        ("round(2.675; 2)", "2,68"),
        ("round(-0.5)", "-1"),
        ("floor(-0.5)", "-1"),
        ("ceil(-0.5)", "0"),
        ("17 mod 5", "2"),
        ("2pi", "6,28318530717959"),
        ("√16 + ∛8", "6"),
        ("cbrt(-8)", "-2"),
        ("root(81; 4)", "3"),
        ("5²+12²", "169"),
        ("2³", "8"),
        ("((1+2)*(3+4))/7", "3"),
        ("1/7*7", "1"),
        ("0.1*3 - 0.3", "0"),
        ("99999999999999999999 + 1", "1e20"),
        ("1/1024", "0,0009765625"),
    ];
    for (input, want) in cases {
        assert_eq!(calc(input), want, "{input}");
    }
}

#[test]
fn errors() {
    assert_eq!(err("1/0"), CalcError::DivisionByZero);
    assert_eq!(err("1/(1-1)"), CalcError::DivisionByZero);
    assert_eq!(err("0^-1"), CalcError::DivisionByZero);
    assert!(matches!(err("sqrt(-4)"), CalcError::Domain(_)));
    assert!(matches!(err("ln(-1)"), CalcError::Domain(_)));
    assert!(matches!(err("acos(1.5)"), CalcError::Domain(_)));
    assert!(matches!(err("tan(90)"), CalcError::Domain(_)));
    assert!(matches!(err("(-8)^0.5"), CalcError::Domain(_)));
    assert_eq!(err("(-1)!"), CalcError::FactorialArgument);
    assert_eq!(err("1.5!"), CalcError::FactorialArgument);
    assert_eq!(err("10^1000000"), CalcError::Overflow);
    assert_eq!(err("9^9^9"), CalcError::Overflow);
    assert_eq!(err("1e999999999"), CalcError::Overflow);
    assert_eq!(err("exp(1000)"), CalcError::Overflow);
    assert_eq!(err(""), CalcError::Empty);
    assert_eq!(err("   "), CalcError::Empty);
    assert!(matches!(
        err("2 +* 3"),
        CalcError::Syntax { position: 3, .. }
    ));
    assert!(matches!(err("(2+3))"), CalcError::Syntax { .. }));
    assert_eq!(err("x + 1"), CalcError::UnknownName("x".into()));
    assert!(matches!(err("round()"), CalcError::Syntax { .. }));
    let msg = err("1/0").to_string();
    assert_eq!(msg, "division by zero");
}

#[test]
fn settings() {
    let mut c = Calculator::new(Settings {
        angle: AngleUnit::Radians,
        format: FormatOptions::english(),
        ..Settings::default()
    });
    let v = c.evaluate("1234.5 * 2").unwrap_or(Value::Integer(0));
    assert_eq!(c.format(&v), "2,469");
    let v = c.evaluate("1/8").unwrap_or(Value::Integer(0));
    assert_eq!(c.format(&v), "0.125");
    let v = c.evaluate("sin(pi/2)").unwrap_or(Value::Integer(0));
    assert_eq!(c.format(&v), "1");
    c.settings.format.grouping = Some('\u{202F}');
    c.settings.format.decimal_separator = ',';
    let v = c.evaluate("1234567.25").unwrap_or(Value::Integer(0));
    assert_eq!(c.format(&v), "1\u{202F}234\u{202F}567,25");
    c.settings.angle = AngleUnit::Gradians;
    let v = c.evaluate("sin(100)").unwrap_or(Value::Integer(0));
    assert_eq!(c.format(&v), "1");
}

#[test]
fn hostile_inputs_stay_fast() {
    // Every one of these must fail or finish quickly instead of hanging.
    let inputs = [
        "2^(10^9)",
        "3248!",
        "(1/3)^30000",
        "log(10^3000; 1.0000001)",
        "1/3^9999 * 3^9999",
        &"(".repeat(200),
        &"1+".repeat(2000),
        &"1+".repeat(200_000),
        &"(".repeat(100_000),
        &"-".repeat(100_000),
        &"sqrt ".repeat(50_000),
    ];
    for input in inputs {
        let start = Instant::now();
        let mut c = Calculator::default();
        let _ = c.evaluate(input).map(|v| c.format(&v));
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "{input} took {:?}",
            start.elapsed()
        );
    }
}
