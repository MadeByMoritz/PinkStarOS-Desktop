// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The calculator: mode, settings, memory, `ans` and history around the
//! evaluator.

use std::collections::VecDeque;

use num_traits::ToPrimitive;

use crate::{
    error::{CalcError, Result},
    eval::{eval, AngleUnit, Context},
    format::{format_number, FormatOptions},
    lexer::{tokenize, Base, LexMode, Op, Tok, Token},
    number::{Number, Rational},
    parser::{parse, parse_programmer},
    programmer::{binary, eval_int, format_int, IntMode},
};

/// Scientific (decimal) or programmer (integer) mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Decimal numbers and functions.
    Scientific,
    /// Integers of a fixed width.
    Programmer(IntMode),
}

/// A result in either mode.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Scientific mode.
    Number(Number),
    /// Programmer mode: the bit pattern.
    Integer(u64),
}

/// A finished calculation.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    /// The input as typed, or as the keypad shows it.
    pub input: String,
    /// The result.
    pub value: Value,
    /// The result as displayed at the time.
    pub display: String,
}

/// Settings of the calculator.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Unit of angles.
    pub angle: AngleUnit,
    /// Number display.
    pub format: FormatOptions,
    /// Group digits in programmer mode.
    pub group_integers: bool,
    /// Number of history entries kept.
    pub history_limit: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            angle: AngleUnit::Degrees,
            format: FormatOptions::default(),
            group_integers: true,
            history_limit: 100,
        }
    }
}

/// The calculator state shared by the expression line and the keypad.
#[derive(Clone, Debug)]
pub struct Calculator {
    /// Settings; may be changed at any time.
    pub settings: Settings,
    mode: Mode,
    ans: Value,
    memory: Option<Value>,
    history: VecDeque<HistoryEntry>,
}

impl Default for Calculator {
    fn default() -> Self {
        Self::new(Settings::default())
    }
}

/// Converts a value into the representation of `mode`. Numbers become
/// integers by truncation towards zero and wrap at the word width.
pub fn convert(value: &Value, mode: Mode) -> Result<Value> {
    match (value, mode) {
        (Value::Number(n), Mode::Scientific) => Ok(Value::Number(n.clone())),
        (Value::Integer(i), Mode::Programmer(m)) => Ok(Value::Integer(m.wrap(*i))),
        (Value::Number(n), Mode::Programmer(m)) => {
            let r = n.to_rational().ok_or(CalcError::Overflow)?;
            let t = r.trunc();
            // Two's complement wrap of an arbitrarily large integer: keep
            // the low 64 bits.
            let low = (&t & num_bigint::BigInt::from(u64::MAX))
                .to_u64()
                .unwrap_or(0);
            Ok(Value::Integer(m.wrap(low)))
        }
        (Value::Integer(i), Mode::Scientific) => Ok(Value::Number(Number::Exact(
            Rational::from_int(num_bigint::BigInt::from(*i)),
        ))),
    }
}

impl Calculator {
    /// A calculator in scientific mode.
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            mode: Mode::Scientific,
            ans: Value::Number(Number::zero()),
            memory: None,
            history: VecDeque::new(),
        }
    }

    /// Current mode.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Switches the mode, converting `ans` and the memory.
    pub fn set_mode(&mut self, mode: Mode) {
        self.ans = convert(&self.ans, mode).unwrap_or_else(|_| zero(mode));
        self.memory = self.memory.take().and_then(|m| convert(&m, mode).ok());
        self.mode = mode;
    }

    /// Tokenizer syntax of the current mode.
    pub fn lex_mode(&self) -> LexMode {
        match self.mode {
            Mode::Scientific => LexMode::Scientific,
            Mode::Programmer(m) => LexMode::Programmer(m.base),
        }
    }

    /// The last result.
    pub fn ans(&self) -> &Value {
        &self.ans
    }

    /// Evaluates without touching history or `ans`, for a live preview.
    pub fn preview(&self, input: &str) -> Result<Value> {
        let toks = tokenize(input, self.lex_mode())?;
        self.eval_tokens(&toks)
    }

    /// Evaluates text input, records it in the history and sets `ans`.
    pub fn evaluate(&mut self, input: &str) -> Result<Value> {
        let toks = tokenize(input, self.lex_mode())?;
        let value = self.eval_tokens(&toks)?;
        self.record(input.trim().to_owned(), value.clone());
        Ok(value)
    }

    /// Evaluates tokens (the keypad's formula) without side effects.
    pub fn eval_tokens(&self, toks: &[Token]) -> Result<Value> {
        match self.mode {
            Mode::Scientific => {
                let ans = match &self.ans {
                    Value::Number(n) => n.clone(),
                    other => match convert(other, Mode::Scientific)? {
                        Value::Number(n) => n,
                        Value::Integer(_) => Number::zero(),
                    },
                };
                let ctx = Context {
                    angle: self.settings.angle,
                    ans,
                };
                Ok(Value::Number(eval(&parse(toks)?, &ctx)?))
            }
            Mode::Programmer(m) => Ok(Value::Integer(eval_int(&parse_programmer(toks)?, &m)?)),
        }
    }

    /// Stores a finished calculation.
    pub fn record(&mut self, input: String, value: Value) {
        let display = self.format(&value);
        self.ans = value.clone();
        self.history.push_back(HistoryEntry {
            input,
            value,
            display,
        });
        while self.history.len() > self.settings.history_limit {
            self.history.pop_front();
        }
    }

    /// Formats a value for the current mode and settings.
    pub fn format(&self, value: &Value) -> String {
        match (value, self.mode) {
            (Value::Number(n), _) => format_number(n, &self.settings.format),
            (Value::Integer(i), Mode::Programmer(m)) => format_int(
                *i,
                m.base,
                &m,
                self.settings.group_integers,
                self.settings.format.grouping,
            ),
            (Value::Integer(i), Mode::Scientific) => {
                let m = IntMode::default();
                format_int(*i, Base::Dec, &m, true, self.settings.format.grouping)
            }
        }
    }

    /// History, oldest first.
    pub fn history(&self) -> impl Iterator<Item = &HistoryEntry> {
        self.history.iter()
    }

    /// Forgets the history.
    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    /// The memory, `None` when empty (an "M" indicator is off).
    pub fn memory(&self) -> Option<&Value> {
        self.memory.as_ref()
    }

    /// MR: the memory, zero when empty.
    pub fn memory_recall(&self) -> Value {
        self.memory.clone().unwrap_or_else(|| zero(self.mode))
    }

    /// MC.
    pub fn memory_clear(&mut self) {
        self.memory = None;
    }

    /// MS: replaces the memory.
    pub fn memory_store(&mut self, value: &Value) -> Result<()> {
        self.memory = Some(convert(value, self.mode)?);
        Ok(())
    }

    /// M+.
    pub fn memory_add(&mut self, value: &Value) -> Result<()> {
        self.memory_combine(value, Op::Add)
    }

    /// M−.
    pub fn memory_subtract(&mut self, value: &Value) -> Result<()> {
        self.memory_combine(value, Op::Sub)
    }

    fn memory_combine(&mut self, value: &Value, op: Op) -> Result<()> {
        let current = self.memory_recall();
        let value = convert(value, self.mode)?;
        let result = match (current, value, self.mode) {
            (Value::Number(a), Value::Number(b), _) => Value::Number(if op == Op::Add {
                a.add(&b)?
            } else {
                a.sub(&b)?
            }),
            (Value::Integer(a), Value::Integer(b), Mode::Programmer(m)) => {
                Value::Integer(binary(op, a, b, &m)?)
            }
            _ => return Err(CalcError::InvalidInteger("mode mismatch")),
        };
        self.memory = Some(result);
        Ok(())
    }

    /// Text of a token for the formula line.
    pub fn token_text(&self, tok: &Tok) -> String {
        match tok {
            Tok::Num(n) => {
                let s = format_number(n, &self.settings.format);
                if n.is_negative() {
                    format!("({s})")
                } else {
                    s
                }
            }
            Tok::Int(v) => match self.mode {
                Mode::Programmer(m) => format_int(*v as u64, m.base, &m, false, None),
                Mode::Scientific => v.to_string(),
            },
            Tok::Ident(name) => match name.as_str() {
                "pi" => "π".into(),
                "sqrt" => "√".into(),
                other => other.into(),
            },
            Tok::Op(op) => op.symbol().into(),
            Tok::LParen => "(".into(),
            Tok::RParen => ")".into(),
            Tok::Sep => ";".into(),
            Tok::Factorial => "!".into(),
            Tok::Percent => "%".into(),
            Tok::Square => "²".into(),
            Tok::Cube => "³".into(),
            Tok::Sqrt => "√".into(),
        }
    }

    /// The formula line for a token list: binary operators with spaces,
    /// signs and `^` without.
    pub fn tokens_text(&self, toks: &[Token]) -> String {
        let mut out = String::new();
        let mut prev: Option<&Tok> = None;
        for t in toks {
            let operand_end = match prev {
                Some(Tok::Num(_) | Tok::Int(_) | Tok::RParen | Tok::Factorial | Tok::Percent)
                | Some(Tok::Square | Tok::Cube) => true,
                Some(Tok::Ident(n)) => !crate::eval::is_function(n),
                _ => false,
            };
            match &t.tok {
                Tok::Op(Op::Pow) => out.push('^'),
                Tok::Op(op) if *op != Op::Not && operand_end => {
                    out.push(' ');
                    out.push_str(op.symbol());
                    out.push(' ');
                }
                Tok::Op(Op::Not) => out.push_str("not "),
                Tok::Sep => out.push_str("; "),
                other => out.push_str(&self.token_text(other)),
            }
            prev = Some(&t.tok);
        }
        out
    }
}

fn zero(mode: Mode) -> Value {
    match mode {
        Mode::Scientific => Value::Number(Number::zero()),
        Mode::Programmer(_) => Value::Integer(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::programmer::WordWidth;

    #[test]
    fn evaluate_records_history_and_ans() {
        let mut c = Calculator::default();
        let v = c.evaluate("0,1 + 0,2");
        assert_eq!(v.as_ref().map(|v| c.format(v)), Ok("0,3".to_owned()));
        assert_eq!(
            c.evaluate("ans * 10").map(|v| c.format(&v)),
            Ok("3".to_owned())
        );
        let h: Vec<_> = c
            .history()
            .map(|e| (e.input.clone(), e.display.clone()))
            .collect();
        assert_eq!(
            h,
            [
                ("0,1 + 0,2".into(), "0,3".into()),
                ("ans * 10".into(), "3".into())
            ]
        );
        assert!(c.evaluate("1/0").is_err());
        assert_eq!(c.history().count(), 2);
        assert_eq!(c.preview("2+2").map(|v| c.format(&v)), Ok("4".to_owned()));
        assert_eq!(c.history().count(), 2);
        c.settings.history_limit = 1;
        c.evaluate("1").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.history().count(), 1);
        c.clear_history();
        assert_eq!(c.history().count(), 0);
    }

    #[test]
    fn memory_keys() {
        let mut c = Calculator::default();
        assert_eq!(c.memory(), None);
        assert_eq!(c.memory_recall(), Value::Number(Number::zero()));
        let five = Value::Number(Number::from(5));
        c.memory_add(&five).unwrap_or_else(|e| panic!("{e}"));
        c.memory_add(&five).unwrap_or_else(|e| panic!("{e}"));
        c.memory_subtract(&Value::Number(Number::from(3)))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.memory_recall(), Value::Number(Number::from(7)));
        c.memory_store(&five).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.memory_recall(), five);
        c.memory_clear();
        assert_eq!(c.memory(), None);
    }

    #[test]
    fn mode_switch_converts() {
        let mut c = Calculator::default();
        c.evaluate("-1.9").unwrap_or_else(|e| panic!("{e}"));
        c.memory_store(&Value::Number(Number::from(300)))
            .unwrap_or_else(|e| panic!("{e}"));
        let m = IntMode {
            width: WordWidth::W8,
            signed: false,
            base: Base::Hex,
        };
        c.set_mode(Mode::Programmer(m));
        assert_eq!(c.ans(), &Value::Integer(0xFF));
        assert_eq!(c.memory(), Some(&Value::Integer(44)));
        assert_eq!(
            c.evaluate("ff + 1").map(|v| c.format(&v)),
            Ok("0".to_owned())
        );
        c.memory_add(&Value::Integer(250))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.memory(), Some(&Value::Integer(38)));
        assert_eq!(c.evaluate("ab").map(|v| c.format(&v)), Ok("AB".to_owned()));
        c.set_mode(Mode::Scientific);
        assert_eq!(c.ans(), &Value::Number(Number::from(171)));
        assert!(convert(
            &Value::Number(Number::Approx(1e30)),
            Mode::Programmer(IntMode::default())
        )
        .is_ok());
    }

    #[test]
    fn formula_text() {
        let c = Calculator::default();
        let toks = tokenize("2*(3+-4)/sqrt(9)^2+pi", LexMode::Scientific).unwrap_or_default();
        assert_eq!(c.tokens_text(&toks), "2 × (3 + −4) ÷ √(9)^2 + π");
    }
}
