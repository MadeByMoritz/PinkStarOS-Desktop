// SPDX-License-Identifier: LicenseRef-MOL-1.0
use pinkstar_calc::*;
use pinkstar_i18n::{language, tr, Language};
use serde::{Deserialize, Serialize};

#[derive(Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum View {
    #[default]
    Standard,
    Science,
    Code,
}
#[derive(Default, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub view: View,
    pub angle: u8,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Type(String),
    Back,
    Clear,
    Equal,
    View(View),
    Angle,
    Width(WordWidth),
    Sign,
    Base(Base),
    Bit(u32),
    Store,
    Recall,
    Add,
    Sub,
    Forget,
    History,
    Pick(usize),
    Copy,
    Refresh,
}

#[derive(Default)]
pub struct Model {
    pub state: State,
    pub int: IntMode,
    pub history: bool,
    calc: Calculator,
    input: String,
    completed: Option<Value>,
    error: Option<CalcError>,
}
pub struct Display {
    pub state: State,
    pub int: IntMode,
    pub history: bool,
    pub memory: bool,
    pub input: String,
    pub result: String,
    pub error: String,
    pub entries: Vec<(String, String)>,
    pub bits: u64,
    pub copy: Option<String>,
}
pub fn separator() -> char {
    if language() == Language::English {
        '.'
    } else {
        ','
    }
}

fn message(e: &CalcError) -> &'static str {
    match e {
        CalcError::DivisionByZero => tr("Division durch null"),
        CalcError::Domain(_) => tr("Ungültiges Argument"),
        CalcError::Overflow => tr("Ergebnis zu groß"),
        CalcError::FactorialArgument => tr("Natürliche Zahl erforderlich"),
        CalcError::Syntax { .. } | CalcError::Empty => tr("Ausdruck unvollständig oder ungültig"),
        CalcError::UnknownName(_) => tr("Unbekannter Name"),
        CalcError::ArgumentCount { .. } => tr("Falsche Anzahl an Argumenten"),
        CalcError::InvalidInteger(_) => tr("Ungültige Ganzzahl"),
    }
}

impl Model {
    fn value(&self) -> Result<Value> {
        if let Some(v) = &self.completed {
            return Ok(v.clone());
        }
        self.calc.preview(if self.input.is_empty() {
            "0"
        } else {
            &self.input
        })
    }
    fn select(&mut self, v: Value) {
        self.input = self.calc.format(&v);
        self.completed = Some(v);
    }
    fn update(&mut self, a: Action) -> Result<()> {
        use Action::*;
        match a {
            Type(s) => {
                if self.completed.is_some() {
                    if s.starts_with([
                        '+', '-', '−', '*', '×', '/', '÷', '^', '%', '!', '²', '³', '&', '|', '<',
                        '>',
                    ]) || s.starts_with(" mod ")
                    {
                        self.input = if self.completed.as_ref() == Some(self.calc.ans())
                            && self.calc.mode() == Mode::Scientific
                        {
                            "ans".into()
                        } else {
                            format!("({})", self.calc.format(&self.value()?))
                        };
                    } else {
                        self.input.clear()
                    }
                    self.completed = None;
                }
                if self.input.len() + s.len() > 8192 {
                    return Err(CalcError::Overflow);
                }
                self.input.push_str(&s);
            }
            Back => {
                if let Some(v) = self.completed.take() {
                    self.input = self.calc.format(&v)
                }
                self.input.pop();
            }
            Clear => {
                self.input.clear();
                self.completed = None;
            }
            Equal => {
                if self.completed.is_none() {
                    self.completed = Some(self.calc.evaluate(&self.input)?);
                }
            }
            View(v) => self.state.view = v,
            Angle => self.state.angle = (self.state.angle + 1) % 3,
            Width(w) => self.int.width = w,
            Sign => self.int.signed = !self.int.signed,
            Base(b) => self.int.base = b,
            Bit(i) => {
                if let Value::Integer(n) = self.value()? {
                    self.select(Value::Integer(toggle_bit(n, i, &self.int)))
                }
            }
            Store => self.calc.memory_store(&self.value()?)?,
            Recall => self.select(self.calc.memory_recall()),
            Add => self.calc.memory_add(&self.value()?)?,
            Sub => self.calc.memory_subtract(&self.value()?)?,
            Forget => self.calc.memory_clear(),
            History => self.history = !self.history,
            Pick(i) => {
                let item = self.calc.history().nth(i).map(|h| h.value.clone());
                if let Some(v) = item {
                    self.select(convert(&v, self.calc.mode())?)
                }
            }
            Refresh | Copy => {}
        }
        Ok(())
    }
    pub fn apply(&mut self, a: Action) -> Display {
        self.calc.settings.format.decimal_separator = separator();
        self.calc.settings.format.grouping = None;
        self.calc.settings.group_integers = false;
        let copy = a == Action::Copy;
        if a != Action::Refresh && !copy {
            self.error = self.update(a).err();
        }
        self.calc.settings.angle = match self.state.angle {
            1 => AngleUnit::Radians,
            2 => AngleUnit::Gradians,
            _ => AngleUnit::Degrees,
        };
        let mode = if self.state.view == View::Code {
            Mode::Programmer(self.int)
        } else {
            Mode::Scientific
        };
        if mode != self.calc.mode() {
            let v = self.value().and_then(|v| convert(&v, mode));
            self.calc.set_mode(mode);
            if !self.input.is_empty() {
                if let Ok(v) = v {
                    self.select(v)
                }
            }
        }
        let val = self.value();
        let bits = match val {
            Ok(Value::Integer(v)) => v,
            _ => 0,
        };
        let result = val.map(|v| self.calc.format(&v)).unwrap_or_default();
        let local = |s: &str| s.replace(['.', ','], &separator().to_string());
        let mut entries = Vec::new();
        if self.history {
            entries.extend(
                self.calc
                    .history()
                    .map(|h| (local(&h.input), local(&h.display))),
            )
        }
        Display {
            state: self.state,
            int: self.int,
            history: self.history,
            memory: self.calc.memory().is_some(),
            input: local(&self.input),
            copy: copy.then(|| result.clone()),
            result,
            bits,
            error: self.error.as_ref().map(message).unwrap_or_default().into(),
            entries,
        }
    }
}
