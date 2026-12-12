//! Recursive-descent parser that emits postfix bytecode directly (no AST).
//!
//! ```text
//! or      := and ('||' and)*
//! and     := cmp ('&&' cmp)*
//! cmp     := unary (('==' | '!=' | '<' | '<=' | '>' | '>=' | 'in' | '!in') unary
//!                  | '=~' REGEX)?
//! unary   := '!' unary | primary
//! primary := KEY | 'true' | 'false' | NUMBER | STRING | '[' (STRING (',' STRING)*)? ']'
//!          | '(' or ')'
//! ```
//!
//! Comparisons don't chain (`a < b < c` is a syntax error).

use regex_lite::Regex;

use crate::lexer::{tokenize, Tok, Token};
use crate::{Op, Program, Value, WhenError};

pub(crate) fn compile(src: &str) -> Result<Program, WhenError> {
    let mut p = Parser {
        toks: tokenize(src)?,
        at: 0,
        prog: Program {
            source: src.to_owned(),
            ops: Vec::new(),
            keys: Vec::new(),
            consts: Vec::new(),
            regexes: Vec::new(),
            max_depth: 0,
        },
        depth: 0,
    };
    p.or()?;
    let t = p.peek();
    if t.tok != Tok::End {
        return Err(WhenError::new(
            t.pos,
            format!("unexpected {}", describe(&t.tok)),
        ));
    }
    Ok(p.prog)
}

struct Parser {
    toks: Vec<Token>,
    at: usize,
    prog: Program,
    /// Current value-stack depth, to size the evaluator's stack.
    depth: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.toks[self.at]
    }

    fn bump(&mut self) -> Token {
        let t = self.toks[self.at].clone();
        if t.tok != Tok::End {
            self.at += 1;
        }
        t
    }

    /// `delta` is the op's net effect on the value stack.
    fn emit(&mut self, op: Op, delta: isize) {
        self.prog.ops.push(op);
        self.depth = self
            .depth
            .checked_add_signed(delta)
            .expect("stack underflow");
        self.prog.max_depth = self.prog.max_depth.max(self.depth);
    }

    fn or(&mut self) -> Result<(), WhenError> {
        self.and()?;
        while self.peek().tok == Tok::Or {
            self.bump();
            self.short_circuit(Op::JumpIfTrue(0), Self::and)?;
        }
        Ok(())
    }

    fn and(&mut self) -> Result<(), WhenError> {
        self.cmp()?;
        while self.peek().tok == Tok::And {
            self.bump();
            self.short_circuit(Op::JumpIfFalse(0), Self::cmp)?;
        }
        Ok(())
    }

    /// `[lhs] Jump(L) [rhs] Truthy L:` — either path leaves one bool on the stack.
    fn short_circuit(
        &mut self,
        jump: Op,
        rhs: fn(&mut Self) -> Result<(), WhenError>,
    ) -> Result<(), WhenError> {
        let at = self.prog.ops.len();
        self.emit(jump, -1);
        rhs(self)?;
        self.emit(Op::Truthy, 0);
        let target = self.prog.ops.len() as u32;
        match &mut self.prog.ops[at] {
            Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => *t = target,
            _ => unreachable!(),
        }
        Ok(())
    }

    fn cmp(&mut self) -> Result<(), WhenError> {
        self.unary()?;
        let op = match self.peek().tok {
            Tok::Eq => Op::Eq,
            Tok::Ne => Op::Ne,
            Tok::Lt => Op::Lt,
            Tok::Le => Op::Le,
            Tok::Gt => Op::Gt,
            Tok::Ge => Op::Ge,
            Tok::In => Op::In,
            Tok::NotIn => Op::NotIn,
            Tok::Match => {
                self.bump();
                return self.regex();
            }
            _ => return Ok(()),
        };
        self.bump();
        self.unary()?;
        self.emit(op, -1);
        Ok(())
    }

    fn regex(&mut self) -> Result<(), WhenError> {
        let t = self.bump();
        let Tok::Regex(pattern, flags) = t.tok else {
            return Err(expected(&t, "a regex literal after '=~'"));
        };
        let mut prefix = String::new();
        for f in flags.chars() {
            match f {
                'i' | 'm' | 's' => prefix.push(f),
                // JS flags with no meaning for a single boolean test.
                'u' | 'g' | 'y' => {}
                _ => return Err(WhenError::new(t.pos, format!("unknown regex flag '{f}'"))),
            }
        }
        let full = if prefix.is_empty() {
            pattern
        } else {
            format!("(?{prefix}){pattern}")
        };
        let re =
            Regex::new(&full).map_err(|e| WhenError::new(t.pos, format!("invalid regex: {e}")))?;
        self.prog.regexes.push(re);
        self.emit(Op::Match(self.prog.regexes.len() as u32 - 1), 0);
        Ok(())
    }

    fn unary(&mut self) -> Result<(), WhenError> {
        if self.peek().tok == Tok::Not {
            self.bump();
            self.unary()?;
            self.emit(Op::Not, 0);
            return Ok(());
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<(), WhenError> {
        let t = self.bump();
        match t.tok {
            Tok::Key(k) => {
                let idx = match self.prog.keys.iter().position(|x| *x == k) {
                    Some(i) => i,
                    None => {
                        self.prog.keys.push(k);
                        self.prog.keys.len() - 1
                    }
                };
                self.emit(Op::Key(idx as u32), 1);
            }
            Tok::True => self.constant(Value::Bool(true)),
            Tok::False => self.constant(Value::Bool(false)),
            Tok::Num(n) => self.constant(Value::Number(n)),
            Tok::Str(s) => self.constant(Value::String(s)),
            Tok::LBracket => {
                let mut items = Vec::new();
                if self.peek().tok == Tok::RBracket {
                    self.bump();
                } else {
                    loop {
                        let t = self.bump();
                        let Tok::Str(s) = t.tok else {
                            return Err(expected(&t, "a string (arrays hold strings)"));
                        };
                        items.push(s);
                        let t = self.bump();
                        match t.tok {
                            Tok::Comma => {}
                            Tok::RBracket => break,
                            _ => return Err(expected(&t, "',' or ']'")),
                        }
                    }
                }
                self.constant(Value::Array(items));
            }
            Tok::LParen => {
                self.or()?;
                let t = self.bump();
                if t.tok != Tok::RParen {
                    return Err(expected(&t, "')'"));
                }
            }
            Tok::Regex(..) => {
                return Err(WhenError::new(
                    t.pos,
                    "a regex literal is only allowed on the right of '=~'",
                ))
            }
            _ => return Err(expected(&t, "an expression")),
        }
        Ok(())
    }

    fn constant(&mut self, v: Value) {
        self.prog.consts.push(v);
        self.emit(Op::Const(self.prog.consts.len() as u32 - 1), 1);
    }
}

fn expected(t: &Token, what: &str) -> WhenError {
    WhenError::new(
        t.pos,
        format!("expected {what}, found {}", describe(&t.tok)),
    )
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::End => "end of input".into(),
        Tok::Key(k) => format!("key '{k}'"),
        Tok::Str(_) => "a string".into(),
        Tok::Num(_) => "a number".into(),
        Tok::Regex(..) => "a regex literal".into(),
        Tok::True => "'true'".into(),
        Tok::False => "'false'".into(),
        Tok::LParen => "'('".into(),
        Tok::RParen => "')'".into(),
        Tok::LBracket => "'['".into(),
        Tok::RBracket => "']'".into(),
        Tok::Comma => "','".into(),
        Tok::Not => "'!'".into(),
        Tok::And => "'&&'".into(),
        Tok::Or => "'||'".into(),
        Tok::Eq => "'=='".into(),
        Tok::Ne => "'!='".into(),
        Tok::Lt => "'<'".into(),
        Tok::Le => "'<='".into(),
        Tok::Gt => "'>'".into(),
        Tok::Ge => "'>='".into(),
        Tok::Match => "'=~'".into(),
        Tok::In => "'in'".into(),
        Tok::NotIn => "'!in'".into(),
    }
}
