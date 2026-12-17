// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The keypad: a pocket calculator state machine on top of the evaluator.
//!
//! Key presses build the same token list that typed text produces, so both
//! ways of input share one evaluator, one precedence and one percent rule.
//! The number being typed is the *entry*; operators move it into the
//! *formula*. Functions (√, sin, x², …) apply to the entry at once and show
//! their value, the way pocket calculators do; without an entry they open a
//! call whose argument follows. `=` closes open parentheses, evaluates and
//! records the result in the history; pressing it again repeats the last
//! operation (`2 + 3 = =` gives 5, then 8). A digit after a result starts a
//! new calculation, an operator continues with the result.

use crate::{
    calculator::{Calculator, Mode, Value},
    error::{CalcError, Result},
    format::group_digits,
    lexer::{Op, Tok, Token},
    number::Number,
};

/// Functions on the keypad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Function {
    /// √x
    Sqrt,
    /// ∛x
    Cbrt,
    /// sin
    Sin,
    /// cos
    Cos,
    /// tan
    Tan,
    /// sin⁻¹
    Asin,
    /// cos⁻¹
    Acos,
    /// tan⁻¹
    Atan,
    /// sinh
    Sinh,
    /// cosh
    Cosh,
    /// tanh
    Tanh,
    /// ln
    Ln,
    /// log₁₀
    Log,
    /// log₂
    Log2,
    /// eˣ
    Exp,
    /// |x|
    Abs,
    /// Round to an integer.
    Round,
    /// Round down.
    Floor,
    /// Round up.
    Ceil,
}

impl Function {
    /// Name in the expression syntax.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sqrt => "sqrt",
            Self::Cbrt => "cbrt",
            Self::Sin => "sin",
            Self::Cos => "cos",
            Self::Tan => "tan",
            Self::Asin => "asin",
            Self::Acos => "acos",
            Self::Atan => "atan",
            Self::Sinh => "sinh",
            Self::Cosh => "cosh",
            Self::Tanh => "tanh",
            Self::Ln => "ln",
            Self::Log => "log",
            Self::Log2 => "log2",
            Self::Exp => "exp",
            Self::Abs => "abs",
            Self::Round => "round",
            Self::Floor => "floor",
            Self::Ceil => "ceil",
        }
    }
}

/// A key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// 0–9, and A–F (10–15) in programmer mode.
    Digit(u8),
    /// Decimal separator.
    Decimal,
    /// A binary operator (`+ − × ÷ ^ mod`, bit operators in programmer
    /// mode).
    Op(Op),
    /// `%` (modulo in programmer mode).
    Percent,
    /// `=`
    Equals,
    /// C: clear everything except the memory.
    Clear,
    /// CE: clear the entry.
    ClearEntry,
    /// ⌫
    Backspace,
    /// ±
    Negate,
    /// `(`
    OpenParen,
    /// `)`
    CloseParen,
    /// A function.
    Function(Function),
    /// x²
    Square,
    /// x³
    Cube,
    /// 1/x
    Reciprocal,
    /// 10ˣ
    TenPower,
    /// x!
    Factorial,
    /// ⁿ√x: the entry is the radicand, the next entry the degree.
    NthRoot,
    /// π
    Pi,
    /// e
    Euler,
    /// The last result.
    Ans,
    /// M+
    MemoryAdd,
    /// M−
    MemorySubtract,
    /// MR
    MemoryRecall,
    /// MC
    MemoryClear,
    /// MS
    MemoryStore,
    /// Bitwise not (programmer mode).
    BitNot,
}

#[derive(Clone, Debug, PartialEq)]
enum Entry {
    None,
    /// Digits as typed; `.` marks the decimal point, a leading `-` the sign.
    Typing(String),
    /// A value produced by a key, with the tokens that compute it.
    Computed {
        toks: Vec<Token>,
        value: Value,
    },
}

/// The keypad state.
#[derive(Clone, Debug)]
pub struct Keypad {
    formula: Vec<Token>,
    entry: Entry,
    open: usize,
    showing_result: bool,
    repeat: Option<(Op, Vec<Token>)>,
    last_value: Option<Value>,
    error: Option<CalcError>,
}

impl Default for Keypad {
    fn default() -> Self {
        Self::new()
    }
}

fn tok(t: Tok) -> Token {
    Token { tok: t, pos: 0 }
}

fn is_operand_end(t: Option<&Token>) -> bool {
    matches!(
        t.map(|t| &t.tok),
        Some(Tok::Num(_) | Tok::Int(_) | Tok::RParen | Tok::Percent | Tok::Factorial)
            | Some(Tok::Square | Tok::Cube | Tok::Ident(_))
    ) && !matches!(t.map(|t| &t.tok), Some(Tok::Ident(n)) if crate::eval::is_function(n))
}

impl Keypad {
    /// A cleared keypad.
    pub fn new() -> Self {
        Self {
            formula: Vec::new(),
            entry: Entry::None,
            open: 0,
            showing_result: false,
            repeat: None,
            last_value: None,
            error: None,
        }
    }

    /// The error of the last key, if any; cleared by the next key.
    pub fn error(&self) -> Option<&CalcError> {
        self.error.as_ref()
    }

    /// Number of parentheses still open.
    pub fn open_parens(&self) -> usize {
        self.open
    }

    /// Handles a key. Errors are also kept for [`Keypad::display`].
    pub fn press(&mut self, calc: &mut Calculator, key: Key) -> Result<()> {
        if self.error.take().is_some() {
            self.reset();
            if matches!(key, Key::Clear | Key::ClearEntry | Key::Backspace) {
                return Ok(());
            }
        }
        let result = self.handle(calc, key);
        if let Err(e) = &result {
            self.error = Some(e.clone());
        }
        result
    }

    fn reset(&mut self) {
        self.formula.clear();
        self.entry = Entry::None;
        self.open = 0;
        self.showing_result = false;
        self.repeat = None;
        self.last_value = None;
    }

    /// After `=`, an operator or function continues with the result.
    fn continue_from_result(&mut self, calc: &Calculator) {
        if self.showing_result {
            self.showing_result = false;
            self.formula.clear();
            self.open = 0;
            let value = calc.ans().clone();
            self.entry = Entry::Computed {
                toks: vec![value_token(&value)],
                value,
            };
        }
    }

    fn handle(&mut self, calc: &mut Calculator, key: Key) -> Result<()> {
        let programmer = matches!(calc.mode(), Mode::Programmer(_));
        match key {
            Key::Digit(d) => self.digit(calc, d),
            Key::Decimal => {
                if programmer {
                    return Ok(());
                }
                self.start_typing(calc);
                if let Entry::Typing(s) = &mut self.entry {
                    if !s.contains('.') {
                        if s.is_empty() || s == "-" {
                            s.push('0');
                        }
                        s.push('.');
                    }
                }
                Ok(())
            }
            Key::Op(op) => self.operator(calc, op),
            Key::Percent if programmer => self.operator(calc, Op::Mod),
            Key::Percent => self.percent(calc),
            Key::Equals => self.equals(calc),
            Key::Clear => {
                self.reset();
                Ok(())
            }
            Key::ClearEntry => {
                if self.showing_result {
                    self.reset();
                } else {
                    self.entry = Entry::None;
                }
                Ok(())
            }
            Key::Backspace => {
                if let Entry::Typing(s) = &mut self.entry {
                    s.pop();
                    if s.is_empty() || s == "-" {
                        self.entry = Entry::None;
                    }
                } else if !self.showing_result {
                    self.entry = Entry::None;
                }
                Ok(())
            }
            Key::Negate => self.negate(calc),
            Key::OpenParen => {
                if self.showing_result {
                    self.reset();
                }
                self.commit_entry(calc)?;
                self.formula.push(tok(Tok::LParen));
                self.open += 1;
                Ok(())
            }
            Key::CloseParen => {
                if self.open == 0 {
                    return Ok(());
                }
                if matches!(self.entry, Entry::None) && !is_operand_end(self.formula.last()) {
                    return Ok(());
                }
                self.commit_entry(calc)?;
                self.formula.push(tok(Tok::RParen));
                self.open -= 1;
                Ok(())
            }
            Key::Function(f) => {
                if programmer {
                    return Ok(());
                }
                self.continue_from_result(calc);
                if matches!(self.entry, Entry::None) {
                    self.implicit_multiply();
                    self.formula.push(tok(Tok::Ident(f.name().into())));
                    self.formula.push(tok(Tok::LParen));
                    self.open += 1;
                    return Ok(());
                }
                self.wrap_entry(calc, |inner| {
                    let mut t = vec![tok(Tok::Ident(f.name().into())), tok(Tok::LParen)];
                    t.extend(inner);
                    t.push(tok(Tok::RParen));
                    t
                })
            }
            Key::Square | Key::Cube | Key::Factorial if !programmer => {
                let post = match key {
                    Key::Square => Tok::Square,
                    Key::Cube => Tok::Cube,
                    _ => Tok::Factorial,
                };
                self.wrap_entry(calc, |inner| {
                    let mut t = grouped(inner);
                    t.push(tok(post.clone()));
                    t
                })
            }
            Key::Reciprocal if !programmer => self.wrap_entry(calc, |inner| {
                let mut t = vec![tok(Tok::Num(Number::from(1))), tok(Tok::Op(Op::Div))];
                t.extend(grouped(inner));
                t
            }),
            Key::TenPower if !programmer => self.wrap_entry(calc, |inner| {
                let mut t = vec![tok(Tok::Num(Number::from(10))), tok(Tok::Op(Op::Pow))];
                t.extend(grouped(inner));
                t
            }),
            Key::BitNot if programmer => self.wrap_entry(calc, |inner| {
                let mut t = vec![tok(Tok::Op(Op::Not))];
                t.extend(grouped(inner));
                t
            }),
            Key::NthRoot if !programmer => {
                self.continue_from_result(calc);
                let toks = self.entry_tokens(calc)?;
                if toks.is_empty() {
                    return Ok(());
                }
                self.entry = Entry::None;
                self.formula.push(tok(Tok::Ident("root".into())));
                self.formula.push(tok(Tok::LParen));
                self.formula.extend(toks);
                self.formula.push(tok(Tok::Sep));
                self.open += 1;
                Ok(())
            }
            Key::Pi | Key::Euler if !programmer => {
                let name = if key == Key::Pi { "pi" } else { "e" };
                self.set_computed(calc, vec![tok(Tok::Ident(name.into()))])
            }
            Key::Ans => {
                let value = calc.ans().clone();
                self.set_computed(calc, vec![value_token(&value)])
            }
            Key::MemoryRecall => {
                let value = calc.memory_recall();
                self.set_computed(calc, vec![value_token(&value)])
            }
            Key::MemoryAdd | Key::MemorySubtract | Key::MemoryStore => {
                let value = self.current_value(calc)?;
                match key {
                    Key::MemoryAdd => calc.memory_add(&value)?,
                    Key::MemorySubtract => calc.memory_subtract(&value)?,
                    _ => calc.memory_store(&value)?,
                }
                // The entry is finished: the next digit starts a new number.
                if matches!(self.entry, Entry::Typing(_)) {
                    let toks = self.entry_tokens(calc)?;
                    self.entry = Entry::Computed { toks, value };
                }
                Ok(())
            }
            Key::MemoryClear => {
                calc.memory_clear();
                Ok(())
            }
            // Keys of the other mode do nothing.
            Key::Square
            | Key::Cube
            | Key::Factorial
            | Key::Reciprocal
            | Key::TenPower
            | Key::BitNot
            | Key::NthRoot
            | Key::Pi
            | Key::Euler => Ok(()),
        }
    }

    /// Starts typing a new number, clearing a finished result or a computed
    /// entry first.
    fn start_typing(&mut self, calc: &Calculator) {
        if self.showing_result {
            self.reset();
        }
        if matches!(self.entry, Entry::Computed { .. }) {
            self.entry = Entry::None;
        }
        if matches!(self.entry, Entry::None) {
            let _ = calc;
            self.implicit_multiply();
            self.entry = Entry::Typing(String::new());
        }
    }

    /// A number after `)` multiplies, as in `(1 + 2) 3`.
    fn implicit_multiply(&mut self) {
        if matches!(self.entry, Entry::None) && is_operand_end(self.formula.last()) {
            self.formula.push(tok(Tok::Op(Op::Mul)));
        }
    }

    fn digit(&mut self, calc: &Calculator, d: u8) -> Result<()> {
        let radix = match calc.mode() {
            Mode::Scientific => 10,
            Mode::Programmer(m) => m.base.radix(),
        };
        if u32::from(d) >= radix {
            return Ok(());
        }
        self.start_typing(calc);
        let Entry::Typing(s) = &mut self.entry else {
            return Ok(());
        };
        let c = char::from_digit(u32::from(d), radix)
            .map(|c| c.to_ascii_uppercase())
            .unwrap_or('0');
        // Leading zeros carry no information.
        if s == "0" || s == "-0" {
            s.pop();
        }
        s.push(c);
        match calc.mode() {
            Mode::Scientific => {
                let digits = s.chars().filter(char::is_ascii_digit).count();
                if digits > 40 {
                    s.pop();
                }
            }
            Mode::Programmer(m) => {
                let digits = s.trim_start_matches('-');
                let fits = u128::from_str_radix(digits, radix)
                    .is_ok_and(|v| v <= u128::from(m.width.mask()));
                if !fits {
                    s.pop();
                }
            }
        }
        Ok(())
    }

    /// Tokens of the current entry (empty without one).
    fn entry_tokens(&self, calc: &Calculator) -> Result<Vec<Token>> {
        match &self.entry {
            Entry::None => Ok(Vec::new()),
            Entry::Computed { toks, .. } => Ok(toks.clone()),
            Entry::Typing(s) => {
                let neg = s.starts_with('-');
                let digits = s.trim_start_matches('-');
                let digits = if digits.is_empty() { "0" } else { digits };
                let t = match calc.mode() {
                    Mode::Scientific => {
                        let toks =
                            crate::lexer::tokenize(digits, crate::lexer::LexMode::Scientific)?;
                        match toks.into_iter().next().map(|t| t.tok) {
                            Some(Tok::Num(n)) => Tok::Num(if neg { n.neg() } else { n }),
                            _ => {
                                return Err(CalcError::Syntax {
                                    position: 0,
                                    message: "number expected",
                                })
                            }
                        }
                    }
                    Mode::Programmer(m) => {
                        let v = u128::from_str_radix(digits, m.base.radix()).map_err(|_| {
                            CalcError::InvalidInteger("digit not valid in this base")
                        })?;
                        let bits = m.wrap(v as u64);
                        Tok::Int(u128::from(if neg {
                            m.wrap(bits.wrapping_neg())
                        } else {
                            bits
                        }))
                    }
                };
                Ok(vec![tok(t)])
            }
        }
    }

    fn eval_value(&self, calc: &Calculator, toks: &[Token]) -> Result<Value> {
        calc.eval_tokens(toks)
    }

    fn commit_entry(&mut self, calc: &Calculator) -> Result<()> {
        let toks = self.entry_tokens(calc)?;
        if !toks.is_empty() {
            if let Ok(v) = self.eval_value(calc, &toks) {
                self.last_value = Some(v);
            }
            self.formula.extend(toks);
        }
        self.entry = Entry::None;
        Ok(())
    }

    fn set_computed(&mut self, calc: &Calculator, toks: Vec<Token>) -> Result<()> {
        if self.showing_result {
            self.reset();
        }
        // A constant after a typed number multiplies: 2 π.
        if !matches!(self.entry, Entry::None) {
            self.commit_entry(calc)?;
        }
        self.implicit_multiply();
        let value = self.eval_value(calc, &toks)?;
        self.entry = Entry::Computed { toks, value };
        Ok(())
    }

    /// Replaces the entry (or the last result) by `f(entry)` and shows its
    /// value. Without an entry the key is ignored.
    fn wrap_entry(
        &mut self,
        calc: &Calculator,
        f: impl FnOnce(Vec<Token>) -> Vec<Token>,
    ) -> Result<()> {
        self.continue_from_result(calc);
        let inner = self.entry_tokens(calc)?;
        if inner.is_empty() {
            return Ok(());
        }
        let toks = f(inner);
        let value = self.eval_value(calc, &toks)?;
        self.entry = Entry::Computed { toks, value };
        Ok(())
    }

    fn operator(&mut self, calc: &Calculator, op: Op) -> Result<()> {
        self.continue_from_result(calc);
        if matches!(self.entry, Entry::None) {
            match self.formula.last().map(|t| &t.tok) {
                // Changing one's mind: the new operator replaces the old.
                Some(Tok::Op(prev)) if *prev != Op::Not => {
                    if let Some(last) = self.formula.last_mut() {
                        last.tok = Tok::Op(op);
                    }
                    return Ok(());
                }
                // A sign at the start of a group.
                None | Some(Tok::LParen | Tok::Sep) if op == Op::Sub => {
                    self.formula.push(tok(Tok::Op(Op::Sub)));
                    return Ok(());
                }
                None | Some(Tok::LParen | Tok::Sep) => {
                    // Operator without a left operand: use the displayed 0.
                    self.entry = Entry::Typing("0".into());
                }
                _ => {}
            }
        }
        self.commit_entry(calc)?;
        self.formula.push(tok(Tok::Op(op)));
        Ok(())
    }

    fn percent(&mut self, calc: &Calculator) -> Result<()> {
        self.continue_from_result(calc);
        let inner = self.entry_tokens(calc)?;
        if inner.is_empty() {
            return Ok(());
        }
        let mut toks = grouped(inner);
        toks.push(tok(Tok::Percent));
        // Show what the percentage amounts to: after `a +` or `a −` it is
        // b percent of a, as the evaluation will treat it.
        let mut preview = self.formula.clone();
        let base_op = matches!(
            preview.last().map(|t| &t.tok),
            Some(Tok::Op(Op::Add | Op::Sub))
        );
        let value = if base_op {
            preview.pop();
            for _ in 0..self.open {
                preview.push(tok(Tok::RParen));
            }
            let mut share = preview_base(&preview);
            share.push(tok(Tok::Op(Op::Mul)));
            share.extend(toks.iter().cloned());
            self.eval_value(calc, &share)?
        } else {
            self.eval_value(calc, &toks)?
        };
        self.entry = Entry::Computed { toks, value };
        Ok(())
    }

    fn negate(&mut self, calc: &Calculator) -> Result<()> {
        if let Entry::Typing(s) = &mut self.entry {
            if let Some(rest) = s.strip_prefix('-') {
                *s = rest.to_owned();
            } else {
                s.insert(0, '-');
            }
            return Ok(());
        }
        if matches!(self.entry, Entry::None) && !self.showing_result {
            self.start_typing(calc);
            self.entry = Entry::Typing("-".into());
            return Ok(());
        }
        self.wrap_entry(calc, |inner| {
            let mut t = vec![tok(Tok::Op(Op::Sub))];
            t.extend(grouped(inner));
            grouped(t)
        })
    }

    /// The value shown right now.
    pub fn current_value(&self, calc: &Calculator) -> Result<Value> {
        match &self.entry {
            Entry::Computed { value, .. } => Ok(value.clone()),
            Entry::Typing(_) => self.eval_value(calc, &self.entry_tokens(calc)?),
            Entry::None if self.showing_result => Ok(calc.ans().clone()),
            Entry::None => Ok(self
                .last_value
                .clone()
                .unwrap_or_else(|| match calc.mode() {
                    Mode::Scientific => Value::Number(Number::zero()),
                    Mode::Programmer(_) => Value::Integer(0),
                })),
        }
    }

    fn equals(&mut self, calc: &mut Calculator) -> Result<()> {
        if self.showing_result {
            let Some((op, operand)) = self.repeat.clone() else {
                return Ok(());
            };
            let mut toks = vec![value_token(calc.ans())];
            toks.push(tok(Tok::Op(op)));
            toks.extend(operand);
            let value = calc.eval_tokens(&toks)?;
            self.formula = toks;
            calc.record(calc.tokens_text(&self.formula), value);
            return Ok(());
        }
        self.commit_entry(calc)?;
        if self.formula.is_empty() {
            return Ok(());
        }
        // A trailing operator has no right operand; drop it.
        while matches!(
            self.formula.last().map(|t| &t.tok),
            Some(Tok::Op(_) | Tok::Sep)
        ) {
            self.formula.pop();
        }
        for _ in 0..self.open {
            self.formula.push(tok(Tok::RParen));
        }
        self.open = 0;
        let value = calc.eval_tokens(&self.formula)?;
        self.repeat = last_operation(&self.formula);
        calc.record(calc.tokens_text(&self.formula), value);
        self.showing_result = true;
        self.entry = Entry::None;
        Ok(())
    }

    /// Main display: the entry, the result or the error message.
    pub fn display(&self, calc: &Calculator) -> String {
        if let Some(e) = &self.error {
            return e.to_string();
        }
        if let Entry::Typing(s) = &self.entry {
            return typed_text(s, calc);
        }
        match self.current_value(calc) {
            Ok(v) => calc.format(&v),
            Err(e) => e.to_string(),
        }
    }

    /// The formula line above the display (`2 + 3 × ` while typing,
    /// `2 + 3 × 4 =` after a result).
    pub fn formula(&self, calc: &Calculator) -> String {
        let mut text = calc.tokens_text(&self.formula);
        if self.showing_result {
            text.push_str(" =");
        }
        text
    }

    /// Live result of everything typed so far, if it can be evaluated (for
    /// a preview line).
    pub fn preview(&self, calc: &Calculator) -> Option<Value> {
        let mut toks = self.formula.clone();
        toks.extend(self.entry_tokens(calc).ok()?);
        while matches!(toks.last().map(|t| &t.tok), Some(Tok::Op(_) | Tok::Sep)) {
            toks.pop();
        }
        calc.eval_tokens(&toks).ok()
    }
}

/// A token for a value: exact numbers and integers keep their full
/// precision.
fn value_token(v: &Value) -> Token {
    match v {
        Value::Number(n) => tok(Tok::Num(n.clone())),
        Value::Integer(i) => tok(Tok::Int(u128::from(*i))),
    }
}

/// Wraps a multi-token operand in parentheses so a postfix or prefix
/// applies to all of it.
fn grouped(inner: Vec<Token>) -> Vec<Token> {
    let simple = inner.len() == 1
        || (matches!(inner.first().map(|t| &t.tok), Some(Tok::LParen))
            && matches!(inner.last().map(|t| &t.tok), Some(Tok::RParen))
            && balanced_outer(&inner));
    if simple {
        return inner;
    }
    let mut t = Vec::with_capacity(inner.len() + 2);
    t.push(tok(Tok::LParen));
    t.extend(inner);
    t.push(tok(Tok::RParen));
    t
}

/// Whether the first parenthesis closes at the very end (`(a)(b)` does not).
fn balanced_outer(toks: &[Token]) -> bool {
    let mut depth = 0usize;
    for (i, t) in toks.iter().enumerate() {
        match t.tok {
            Tok::LParen => depth += 1,
            Tok::RParen => {
                depth = depth.saturating_sub(1);
                if depth == 0 && i + 1 < toks.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// The left operand for a percentage: everything after the last `(` that
/// is still open, which is what `a + b%` refers to.
fn preview_base(toks: &[Token]) -> Vec<Token> {
    let mut depth = 0usize;
    let mut start = 0;
    for (i, t) in toks.iter().enumerate().rev() {
        match t.tok {
            Tok::RParen => depth += 1,
            Tok::LParen if depth == 0 => {
                start = i + 1;
                break;
            }
            Tok::LParen => depth -= 1,
            _ => {}
        }
    }
    grouped(toks[start..].to_vec())
}

/// The last top-level `op operand` of a formula, for repeated `=`.
fn last_operation(toks: &[Token]) -> Option<(Op, Vec<Token>)> {
    let mut depth = 0usize;
    for (i, t) in toks.iter().enumerate().rev() {
        match &t.tok {
            Tok::RParen => depth += 1,
            Tok::LParen => depth = depth.saturating_sub(1),
            Tok::Op(op) if depth == 0 && i > 0 && *op != Op::Not => {
                let operand = toks[i + 1..].to_vec();
                if operand.iter().any(|t| matches!(t.tok, Tok::Percent)) {
                    return None;
                }
                // A sign directly after another operator is not binary.
                if matches!(toks[i - 1].tok, Tok::Op(_) | Tok::LParen) {
                    continue;
                }
                return Some((*op, operand));
            }
            _ => {}
        }
    }
    None
}

/// The entry while typing, grouped and with the configured separator.
fn typed_text(s: &str, calc: &Calculator) -> String {
    let (neg, rest) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let (int, frac) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    let int = if int.is_empty() { "0" } else { int };
    let grouping = match calc.mode() {
        Mode::Scientific => calc.settings.format.grouping,
        Mode::Programmer(_) => None,
    };
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push_str(&group_digits(int, grouping));
    if let Some(f) = frac {
        out.push(calc.settings.format.decimal_separator);
        out.push_str(f);
    }
    out
}
