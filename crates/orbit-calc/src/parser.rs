// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Recursive descent parser for both modes.
//!
//! Scientific precedence, lowest first:
//!
//! 1. `+ -` (left associative; `a ± b%` is the calculator percentage)
//! 2. `* / mod` and implicit multiplication (`2π`, `3(4+5)`, `2 sqrt 9`)
//! 3. unary `-` and `+` (so `-2^2 = -4`)
//! 4. `^` (right associative; the exponent may carry a sign: `2^-3`)
//! 5. postfix `!`, `%`, `²`, `³`
//! 6. numbers, constants, `(…)`, function calls `f(a; b)` or `f x`
//!
//! Closing parentheses missing at the very end are added, as on a pocket
//! calculator. Two numbers next to each other are an error rather than a
//! product, so `1 000` (with a plain space) cannot silently become 0.
//!
//! Programmer precedence, lowest first (as in C): `|`/`or`/`nor`,
//! `^`/`xor`, `&`/`and`/`nand`, shifts and rotations, `+ -`,
//! `* / %`/`mod`, unary `-`, `~`/`not`.

use crate::{
    error::{CalcError, Result},
    lexer::{Op, Tok, Token},
    number::Number,
};

/// The syntax tree.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    /// A number.
    Num(Number),
    /// An integer (programmer mode).
    Int(u128),
    /// A named constant or `ans`.
    Name(String),
    /// Negation.
    Neg(Box<Expr>),
    /// A binary operation.
    Bin(Op, Box<Expr>, Box<Expr>),
    /// Bitwise not.
    Not(Box<Expr>),
    /// `x%`
    Percent(Box<Expr>),
    /// `x!`
    Factorial(Box<Expr>),
    /// A function call.
    Call(String, Vec<Expr>),
}

fn syntax(position: usize, message: &'static str) -> CalcError {
    CalcError::Syntax { position, message }
}

/// Nesting limit for parentheses, signs and calls, so pasted garbage
/// cannot overflow the stack.
const MAX_DEPTH: usize = 200;

/// Longest accepted token list. Left-associative chains are as deep as
/// they are long, and evaluation recurses along them.
const MAX_TOKENS: usize = 2000;

fn check_size(toks: &[Token]) -> Result<()> {
    if toks.is_empty() {
        return Err(CalcError::Empty);
    }
    if toks.len() > MAX_TOKENS {
        return Err(syntax(toks[MAX_TOKENS].pos, "input too long"));
    }
    Ok(())
}

struct Parser<'a> {
    toks: &'a [Token],
    i: usize,
    end_pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Tok> {
        self.toks.get(self.i).map(|t| &t.tok)
    }

    fn pos(&self) -> usize {
        self.toks.get(self.i).map_or(self.end_pos, |t| t.pos)
    }

    fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(syntax(self.pos(), "nested too deeply"));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        if self.peek() == Some(tok) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn eat_op(&mut self, ops: &[Op]) -> Option<Op> {
        match self.peek() {
            Some(Tok::Op(op)) if ops.contains(op) => {
                self.i += 1;
                Some(*op)
            }
            _ => None,
        }
    }

    fn finish(&self) -> Result<()> {
        match self.peek() {
            None => Ok(()),
            Some(Tok::RParen) => Err(syntax(self.pos(), "unmatched closing parenthesis")),
            Some(Tok::Num(_) | Tok::Int(_)) => Err(syntax(self.pos(), "operator expected")),
            Some(_) => Err(syntax(self.pos(), "unexpected symbol")),
        }
    }

    /// `)` or the end of the input (auto-close).
    fn close(&mut self) -> Result<()> {
        if self.eat(&Tok::RParen) || self.peek().is_none() {
            Ok(())
        } else {
            Err(syntax(self.pos(), "closing parenthesis expected"))
        }
    }

    // ---- scientific ----

    fn sum(&mut self) -> Result<Expr> {
        let mut lhs = self.product()?;
        while let Some(op) = self.eat_op(&[Op::Add, Op::Sub]) {
            let rhs = self.product()?;
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn starts_operand(&self) -> bool {
        matches!(self.peek(), Some(Tok::Ident(_) | Tok::LParen | Tok::Sqrt))
    }

    fn product(&mut self) -> Result<Expr> {
        let mut lhs = self.unary()?;
        loop {
            if let Some(op) = self.eat_op(&[Op::Mul, Op::Div, Op::Mod]) {
                let rhs = self.unary()?;
                lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
            } else if self.starts_operand() {
                let rhs = self.power()?;
                lhs = Expr::Bin(Op::Mul, Box::new(lhs), Box::new(rhs));
            } else {
                return Ok(lhs);
            }
        }
    }

    fn unary(&mut self) -> Result<Expr> {
        self.enter()?;
        let e = self.unary_inner();
        self.leave();
        e
    }

    fn unary_inner(&mut self) -> Result<Expr> {
        if self.eat_op(&[Op::Sub]).is_some() {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.eat_op(&[Op::Add]).is_some() {
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Result<Expr> {
        let base = self.postfix()?;
        if self.eat_op(&[Op::Pow]).is_some() {
            let exp = self.unary()?;
            return Ok(Expr::Bin(Op::Pow, Box::new(base), Box::new(exp)));
        }
        Ok(base)
    }

    fn postfix(&mut self) -> Result<Expr> {
        let mut e = self.primary()?;
        loop {
            e = match self.peek() {
                Some(Tok::Factorial) => Expr::Factorial(Box::new(e)),
                Some(Tok::Percent) => Expr::Percent(Box::new(e)),
                Some(Tok::Square) => Expr::Bin(Op::Pow, Box::new(e), Box::new(Expr::Num(2.into()))),
                Some(Tok::Cube) => Expr::Bin(Op::Pow, Box::new(e), Box::new(Expr::Num(3.into()))),
                _ => return Ok(e),
            };
            self.i += 1;
        }
    }

    fn primary(&mut self) -> Result<Expr> {
        let pos = self.pos();
        let Some(tok) = self.peek() else {
            return Err(syntax(pos, "number expected"));
        };
        self.i += 1;
        match tok {
            Tok::Num(n) => Ok(Expr::Num(n.clone())),
            Tok::LParen => {
                let e = self.sum()?;
                self.close()?;
                Ok(e)
            }
            Tok::Sqrt => Ok(Expr::Call("sqrt".into(), vec![self.call_operand()?])),
            Tok::Ident(name) => {
                if crate::eval::is_function(name) {
                    let args = if self.eat(&Tok::LParen) {
                        let mut args = vec![self.sum()?];
                        while self.eat(&Tok::Sep) {
                            args.push(self.sum()?);
                        }
                        self.close()?;
                        args
                    } else {
                        vec![self.call_operand()?]
                    };
                    Ok(Expr::Call(name.clone(), args))
                } else {
                    Ok(Expr::Name(name.clone()))
                }
            }
            _ => Err(syntax(pos, "number expected")),
        }
    }

    /// Operand of a function written without parentheses (`sin 30`, `√2`):
    /// a power with an optional sign, so `√2^2 = √(2^2)` and `sin -30`
    /// works, but `sin 30 + 1 = sin(30) + 1`.
    fn call_operand(&mut self) -> Result<Expr> {
        self.enter()?;
        let e = if self.eat_op(&[Op::Sub]).is_some() {
            self.call_operand().map(|e| Expr::Neg(Box::new(e)))
        } else {
            self.power()
        };
        self.leave();
        e
    }

    // ---- programmer ----

    fn level(&mut self, depth: usize) -> Result<Expr> {
        const LEVELS: [&[Op]; 6] = [
            &[Op::Or, Op::Nor],
            &[Op::Xor],
            &[Op::And, Op::Nand],
            &[Op::Shl, Op::Shr, Op::Rol, Op::Ror],
            &[Op::Add, Op::Sub],
            &[Op::Mul, Op::Div, Op::Mod],
        ];
        let Some(ops) = LEVELS.get(depth) else {
            return self.int_unary();
        };
        let mut lhs = self.level(depth + 1)?;
        while let Some(op) = self.eat_op(ops) {
            let rhs = self.level(depth + 1)?;
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn int_unary(&mut self) -> Result<Expr> {
        self.enter()?;
        let e = self.int_unary_inner();
        self.leave();
        e
    }

    fn int_unary_inner(&mut self) -> Result<Expr> {
        if self.eat_op(&[Op::Sub]).is_some() {
            return Ok(Expr::Neg(Box::new(self.int_unary()?)));
        }
        if self.eat_op(&[Op::Add]).is_some() {
            return self.int_unary();
        }
        if self.eat_op(&[Op::Not]).is_some() {
            return Ok(Expr::Not(Box::new(self.int_unary()?)));
        }
        let pos = self.pos();
        match self.peek() {
            Some(Tok::Int(v)) => {
                self.i += 1;
                Ok(Expr::Int(*v))
            }
            Some(Tok::LParen) => {
                self.i += 1;
                let e = self.level(0)?;
                self.close()?;
                Ok(e)
            }
            _ => Err(syntax(pos, "number expected")),
        }
    }
}

fn end_pos(toks: &[Token]) -> usize {
    toks.last().map_or(0, |t| t.pos + 1)
}

/// Parses scientific tokens.
pub fn parse(toks: &[Token]) -> Result<Expr> {
    check_size(toks)?;
    let mut p = Parser {
        toks,
        i: 0,
        end_pos: end_pos(toks),
        depth: 0,
    };
    let e = p.sum()?;
    p.finish()?;
    Ok(e)
}

/// Parses programmer tokens.
pub fn parse_programmer(toks: &[Token]) -> Result<Expr> {
    check_size(toks)?;
    let mut p = Parser {
        toks,
        i: 0,
        end_pos: end_pos(toks),
        depth: 0,
    };
    let e = p.level(0)?;
    p.finish()?;
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::{tokenize, Base, LexMode};

    fn tree(s: &str) -> String {
        let toks = tokenize(s, LexMode::Scientific).unwrap_or_else(|e| panic!("{s}: {e}"));
        show(&parse(&toks).unwrap_or_else(|e| panic!("{s}: {e}")))
    }

    fn show(e: &Expr) -> String {
        match e {
            Expr::Num(n) => format!("{}", n.to_f64()),
            Expr::Int(v) => v.to_string(),
            Expr::Name(n) => n.clone(),
            Expr::Neg(a) => format!("(-{})", show(a)),
            Expr::Not(a) => format!("(~{})", show(a)),
            Expr::Bin(op, a, b) => format!("({} {} {})", show(a), op.symbol(), show(b)),
            Expr::Percent(a) => format!("({}%)", show(a)),
            Expr::Factorial(a) => format!("({}!)", show(a)),
            Expr::Call(f, args) => format!(
                "{f}[{}]",
                args.iter().map(show).collect::<Vec<_>>().join("; ")
            ),
        }
    }

    #[test]
    fn precedence() {
        assert_eq!(tree("1+2*3"), "(1 + (2 × 3))");
        assert_eq!(tree("2^3^2"), "(2 ^ (3 ^ 2))");
        assert_eq!(tree("-2^2"), "(-(2 ^ 2))");
        assert_eq!(tree("2^-3"), "(2 ^ (-3))");
        assert_eq!(tree("8/2/2"), "((8 ÷ 2) ÷ 2)");
        assert_eq!(tree("1-2-3"), "((1 − 2) − 3)");
        assert_eq!(tree("3!^2"), "((3!) ^ 2)");
        assert_eq!(tree("2^3!"), "(2 ^ (3!))");
        assert_eq!(tree("5²"), "(5 ^ 2)");
        assert_eq!(tree("100+10%"), "(100 + (10%))");
        assert_eq!(tree("7 mod 3 + 1"), "((7 mod 3) + 1)");
    }

    #[test]
    fn implicit_multiplication_and_calls() {
        assert_eq!(tree("2pi"), "(2 × pi)");
        assert_eq!(tree("2(3+4)"), "(2 × (3 + 4))");
        assert_eq!(tree("(1)(2)"), "(1 × 2)");
        assert_eq!(tree("2√9"), "(2 × sqrt[9])");
        assert_eq!(tree("√2^2"), "sqrt[(2 ^ 2)]");
        assert_eq!(tree("sin 30 + 1"), "(sin[30] + 1)");
        assert_eq!(tree("sin -30"), "sin[(-30)]");
        assert_eq!(tree("root(27; 3)"), "root[27; 3]");
        assert_eq!(tree("2 sin(30)"), "(2 × sin[30])");
    }

    #[test]
    fn auto_close_and_errors() {
        assert_eq!(tree("2*(3+4"), "(2 × (3 + 4))");
        assert_eq!(tree("sqrt(sqrt(16"), "sqrt[sqrt[16]]");
        let err = |s: &str| {
            let toks = tokenize(s, LexMode::Scientific).unwrap_or_else(|e| panic!("{s}: {e}"));
            parse(&toks).err()
        };
        assert!(matches!(
            err("1 2"),
            Some(CalcError::Syntax { position: 2, .. })
        ));
        assert!(matches!(
            err("(1+2))"),
            Some(CalcError::Syntax { position: 5, .. })
        ));
        assert!(matches!(err("1+"), Some(CalcError::Syntax { .. })));
        assert!(matches!(
            err("*2"),
            Some(CalcError::Syntax { position: 0, .. })
        ));
        assert!(matches!(err("(2 3)"), Some(CalcError::Syntax { .. })));
        assert_eq!(err(""), Some(CalcError::Empty));
    }

    #[test]
    fn programmer_precedence() {
        let p = |s: &str| {
            let toks =
                tokenize(s, LexMode::Programmer(Base::Dec)).unwrap_or_else(|e| panic!("{s}: {e}"));
            show(&parse_programmer(&toks).unwrap_or_else(|e| panic!("{s}: {e}")))
        };
        assert_eq!(p("1 | 2 & 3"), "(1 or (2 and 3))");
        assert_eq!(p("1 ^ 2 | 3"), "((1 xor 2) or 3)");
        assert_eq!(p("1 << 2 + 3"), "(1 << (2 + 3))");
        assert_eq!(p("~1 * -2"), "((~1) × (-2))");
        assert_eq!(p("(1 | 2) & 3"), "((1 or 2) and 3)");
        assert_eq!(p("7 % 4"), "(7 mod 4)");
    }
}
