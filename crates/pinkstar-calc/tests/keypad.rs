// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Key sequences as a user would press them.

use pinkstar_calc::{
    AngleUnit, Base, CalcError, Calculator, Function, IntMode, Key, Keypad, Mode, Op, WordWidth,
};

fn keys(spec: &str) -> Vec<Key> {
    // A tiny notation: digits, . + - * / ^ ( ) = % and words in brackets.
    let mut out = Vec::new();
    let mut chars = spec.chars().peekable();
    while let Some(c) = chars.next() {
        let k = match c {
            '0'..='9' => Key::Digit(c as u8 - b'0'),
            'A'..='F' => Key::Digit(c as u8 - b'A' + 10),
            '.' => Key::Decimal,
            '+' => Key::Op(Op::Add),
            '-' => Key::Op(Op::Sub),
            '*' => Key::Op(Op::Mul),
            '/' => Key::Op(Op::Div),
            '^' => Key::Op(Op::Pow),
            '(' => Key::OpenParen,
            ')' => Key::CloseParen,
            '=' => Key::Equals,
            '%' => Key::Percent,
            ' ' => continue,
            '[' => {
                let word: String = chars.by_ref().take_while(|c| *c != ']').collect();
                match word.as_str() {
                    "sqrt" => Key::Function(Function::Sqrt),
                    "sin" => Key::Function(Function::Sin),
                    "ln" => Key::Function(Function::Ln),
                    "neg" => Key::Negate,
                    "sq" => Key::Square,
                    "inv" => Key::Reciprocal,
                    "fact" => Key::Factorial,
                    "root" => Key::NthRoot,
                    "pi" => Key::Pi,
                    "ans" => Key::Ans,
                    "back" => Key::Backspace,
                    "C" => Key::Clear,
                    "CE" => Key::ClearEntry,
                    "M+" => Key::MemoryAdd,
                    "M-" => Key::MemorySubtract,
                    "MR" => Key::MemoryRecall,
                    "MC" => Key::MemoryClear,
                    "MS" => Key::MemoryStore,
                    "not" => Key::BitNot,
                    "and" => Key::Op(Op::And),
                    "shl" => Key::Op(Op::Shl),
                    "10x" => Key::TenPower,
                    other => panic!("unknown key {other}"),
                }
            }
            other => panic!("unknown key {other}"),
        };
        out.push(k);
    }
    out
}

fn run(calc: &mut Calculator, pad: &mut Keypad, spec: &str) -> String {
    for k in keys(spec) {
        let _ = pad.press(calc, k);
    }
    pad.display(calc)
}

fn fresh(spec: &str) -> String {
    let mut calc = Calculator::default();
    let mut pad = Keypad::new();
    run(&mut calc, &mut pad, spec)
}

#[test]
fn basic_sequences() {
    assert_eq!(fresh("2+3*4="), "14");
    assert_eq!(fresh(".1+.2="), "0,3");
    assert_eq!(fresh("1/3*3="), "1");
    assert_eq!(fresh("(2+3)*4="), "20");
    assert_eq!(fresh("2*(3+4"), "4");
    assert_eq!(fresh("2*(3+4="), "14");
    assert_eq!(fresh("1234567"), "1.234.567");
    assert_eq!(fresh("12.50"), "12,50");
    assert_eq!(fresh("007"), "7");
    assert_eq!(fresh("2^10="), "1.024");
    assert_eq!(fresh("2+*3="), "6");
    assert_eq!(fresh("5+="), "5");
    assert_eq!(fresh("*3="), "0");
}

#[test]
fn repeat_and_continue() {
    let mut calc = Calculator::default();
    let mut pad = Keypad::new();
    assert_eq!(run(&mut calc, &mut pad, "2+3="), "5");
    assert_eq!(pad.formula(&calc), "2 + 3 =");
    assert_eq!(run(&mut calc, &mut pad, "="), "8");
    assert_eq!(run(&mut calc, &mut pad, "="), "11");
    assert_eq!(run(&mut calc, &mut pad, "*2="), "22");
    assert_eq!(run(&mut calc, &mut pad, "4"), "4");
    assert_eq!(pad.formula(&calc), "");
    assert_eq!(run(&mut calc, &mut pad, "+1="), "5");
    assert_eq!(calc.history().count(), 5);
}

#[test]
fn percent_keys() {
    let mut calc = Calculator::default();
    let mut pad = Keypad::new();
    assert_eq!(run(&mut calc, &mut pad, "200+10%"), "20");
    assert_eq!(run(&mut calc, &mut pad, "="), "220");
    assert_eq!(fresh("200-10%="), "180");
    assert_eq!(fresh("200*10%="), "20");
    assert_eq!(fresh("50%"), "0,5");
}

#[test]
fn functions_and_editing() {
    assert_eq!(fresh("9[sqrt]"), "3");
    assert_eq!(fresh("9[sqrt]+1="), "4");
    assert_eq!(fresh("30[sin]"), "0,5");
    assert_eq!(fresh("[sin]30)="), "0,5");
    assert_eq!(fresh("5[neg]*2="), "-10");
    assert_eq!(fresh("[neg]5+1="), "-4");
    assert_eq!(fresh("4[sq]"), "16");
    assert_eq!(fresh("4[inv]"), "0,25");
    assert_eq!(fresh("5[fact]"), "120");
    assert_eq!(fresh("27[root]3="), "3");
    assert_eq!(fresh("3[10x]"), "1.000");
    assert_eq!(fresh("123[back]"), "12");
    assert_eq!(fresh("1[back]"), "0");
    assert_eq!(fresh("2+3[CE]4="), "6");
    assert_eq!(fresh("2+3[C]"), "0");
    assert_eq!(fresh("2[pi]="), "6,28318530717959");
    assert_eq!(fresh("(1+2)3="), "9");
    let mut calc = Calculator::default();
    let mut pad = Keypad::new();
    run(&mut calc, &mut pad, "2+3*4");
    assert_eq!(pad.formula(&calc), "2 + 3 × ");
    let preview = pad.preview(&calc).map(|v| calc.format(&v));
    assert_eq!(preview.as_deref(), Some("14"));
}

#[test]
fn errors_and_recovery() {
    let mut calc = Calculator::default();
    let mut pad = Keypad::new();
    run(&mut calc, &mut pad, "1/0=");
    assert_eq!(pad.error(), Some(&CalcError::DivisionByZero));
    assert_eq!(pad.display(&calc), "division by zero");
    assert_eq!(run(&mut calc, &mut pad, "7"), "7");
    assert_eq!(pad.error(), None);
    run(&mut calc, &mut pad, "[C]0[ln]");
    assert!(matches!(pad.error(), Some(CalcError::Domain(_))));
    assert_eq!(run(&mut calc, &mut pad, "[C]"), "0");
}

#[test]
fn memory_keys() {
    let mut calc = Calculator::default();
    let mut pad = Keypad::new();
    run(&mut calc, &mut pad, "5[M+]3[M+]2[M-]");
    assert_eq!(run(&mut calc, &mut pad, "[C][MR]"), "6");
    assert_eq!(run(&mut calc, &mut pad, "*2="), "12");
    run(&mut calc, &mut pad, "[MS]");
    assert_eq!(run(&mut calc, &mut pad, "[C][MR]+[ans]="), "24");
    run(&mut calc, &mut pad, "[MC]");
    assert!(calc.memory().is_none());
}

#[test]
fn angle_units_apply() {
    let mut calc = Calculator::default();
    calc.settings.angle = AngleUnit::Radians;
    let mut pad = Keypad::new();
    assert_eq!(run(&mut calc, &mut pad, "[pi][sin]"), "0");
    assert_eq!(
        calc.evaluate("cos(pi)").map(|v| calc.format(&v)),
        Ok("-1".into())
    );
}

#[test]
fn programmer_keypad() {
    let mut calc = Calculator::default();
    calc.set_mode(Mode::Programmer(IntMode {
        width: WordWidth::W8,
        signed: false,
        base: Base::Hex,
    }));
    let mut pad = Keypad::new();
    assert_eq!(run(&mut calc, &mut pad, "FF+1="), "0");
    assert_eq!(run(&mut calc, &mut pad, "[C]FFF"), "FF");
    assert_eq!(run(&mut calc, &mut pad, "[C]F0[and]3C="), "30");
    assert_eq!(run(&mut calc, &mut pad, "[C]1[shl]7="), "80");
    assert_eq!(run(&mut calc, &mut pad, "[C]F[not]"), "F0");
    assert_eq!(run(&mut calc, &mut pad, "[C]7%3="), "1");
    assert_eq!(run(&mut calc, &mut pad, "[C]1.5"), "15");
    calc.set_mode(Mode::Programmer(IntMode {
        width: WordWidth::W8,
        signed: true,
        base: Base::Dec,
    }));
    assert_eq!(run(&mut calc, &mut pad, "[C]100+100="), "-56");
    assert_eq!(run(&mut calc, &mut pad, "[C]5[neg]*3="), "-15");
    assert_eq!(run(&mut calc, &mut pad, "[C]9A"), "9");
}
