//! The when-clause engine: one expression language over context keys,
//! compiled once into a tiny postfix bytecode and evaluated without allocation
//! on the hot path. The same crate is compiled to wasm32 for the shell
//! (`atomo-when-wasm`), so menus evaluate identically on both sides and
//! a 300-item context menu stays fast.
//!
//! ```text
//! selection.count >= 1 && pane.location.caps.write && !pane.location.isVirtual
//! platform.os == 'macos' || config.acme.foo.enabled
//! pane.viewMode in ['grid', 'gallery'] && selection.commonMimeGroup == 'image'
//! ```
//!
//! Semantics (shared with the TS wrapper; `tests/cases.json` is the parity table):
//! - **Values** are booleans, numbers (f64), strings, string arrays, or
//!   *undefined* (a missing key). Falsy: `false`, `0`, NaN, `""`, `[]`, undefined.
//! - **No coercion.** `==`/`!=` compare like-typed values only; mismatched types
//!   are unequal (`1 == '1'` is false). `< <= > >=` compare numbers numerically
//!   and strings by code point; any other pairing is false.
//! - **Undefined** makes every comparison false, except `!=` which is true.
//! - `x in arr` is true when `x` is a string element of the string array `arr`
//!   (a literal or a key holding an array); `!in` is its exact negation.
//! - `s =~ /re/flags` matches a string against a regex compiled at compile time
//!   (flags `i m s`; `u g y` are accepted and ignored). Non-strings don't match.
//! - Precedence: `!` > comparisons > `&&` > `||`. `&&`/`||` short-circuit and
//!   yield booleans.
//! - Keys are dotted identifiers that may contain `-`, `_`, `$` and digits
//!   (`config.acme.image-tools.enabled`); there is no arithmetic. `true`,
//!   `false` and `in` are reserved.

mod compile;
mod lexer;

use std::collections::{BTreeMap, HashMap};
use std::hash::BuildHasher;

use regex_lite::Regex;

/// A syntax error, with the byte offset into the source where it was detected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message} at {position}")]
pub struct WhenError {
    pub position: usize,
    pub message: String,
}

impl WhenError {
    fn new(position: usize, message: impl Into<String>) -> Self {
        Self {
            position,
            message: message.into(),
        }
    }
}

/// An owned context value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<String>),
}

impl Value {
    pub fn as_ref(&self) -> ValueRef<'_> {
        match self {
            Value::Bool(b) => ValueRef::Bool(*b),
            Value::Number(n) => ValueRef::Number(*n),
            Value::String(s) => ValueRef::String(s),
            Value::Array(a) => ValueRef::Array(ListRef::Strings(a)),
        }
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Number(v)
    }
}
impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Value::Number(v as f64)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::String(v.to_owned())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::String(v)
    }
}
impl From<Vec<String>> for Value {
    fn from(v: Vec<String>) -> Self {
        Value::Array(v)
    }
}

/// A borrowed context value; what [`Context::get`] hands the evaluator.
#[derive(Debug, Clone, Copy)]
pub enum ValueRef<'a> {
    Bool(bool),
    Number(f64),
    String(&'a str),
    Array(ListRef<'a>),
}

/// A borrowed string array. JSON arrays are borrowed as-is; their non-string
/// elements are invisible (skipped by iteration, equality and `in`).
#[derive(Debug, Clone, Copy)]
pub enum ListRef<'a> {
    Strings(&'a [String]),
    #[cfg(feature = "json")]
    Json(&'a [serde_json::Value]),
}

impl<'a> ListRef<'a> {
    pub fn iter(self) -> Box<dyn Iterator<Item = &'a str> + 'a> {
        match self {
            ListRef::Strings(s) => Box::new(s.iter().map(String::as_str)),
            #[cfg(feature = "json")]
            ListRef::Json(s) => Box::new(s.iter().filter_map(serde_json::Value::as_str)),
        }
    }

    pub fn contains(self, needle: &str) -> bool {
        match self {
            ListRef::Strings(s) => s.iter().any(|x| x == needle),
            #[cfg(feature = "json")]
            ListRef::Json(s) => s.iter().any(|x| x.as_str() == Some(needle)),
        }
    }

    pub fn is_empty(self) -> bool {
        match self {
            ListRef::Strings(s) => s.is_empty(),
            #[cfg(feature = "json")]
            ListRef::Json(s) => !s.iter().any(serde_json::Value::is_string),
        }
    }

    fn eq(self, other: ListRef<'_>) -> bool {
        let (mut a, mut b) = (self.iter(), other.iter());
        loop {
            match (a.next(), b.next()) {
                (None, None) => return true,
                (Some(x), Some(y)) if x == y => {}
                _ => return false,
            }
        }
    }
}

/// Where keys are looked up. `None` is *undefined*.
pub trait Context {
    fn get(&self, key: &str) -> Option<ValueRef<'_>>;
}

impl<S: BuildHasher> Context for HashMap<String, Value, S> {
    fn get(&self, key: &str) -> Option<ValueRef<'_>> {
        HashMap::get(self, key).map(Value::as_ref)
    }
}

impl Context for BTreeMap<String, Value> {
    fn get(&self, key: &str) -> Option<ValueRef<'_>> {
        BTreeMap::get(self, key).map(Value::as_ref)
    }
}

impl<C: Context + ?Sized> Context for &C {
    fn get(&self, key: &str) -> Option<ValueRef<'_>> {
        (**self).get(key)
    }
}

/// Flat keys only: `{"selection.count": 2}`. `null` and objects are undefined.
#[cfg(feature = "json")]
impl Context for serde_json::Map<String, serde_json::Value> {
    fn get(&self, key: &str) -> Option<ValueRef<'_>> {
        serde_json::Map::get(self, key).and_then(json_ref)
    }
}

#[cfg(feature = "json")]
fn json_ref(v: &serde_json::Value) -> Option<ValueRef<'_>> {
    use serde_json::Value as J;
    match v {
        J::Bool(b) => Some(ValueRef::Bool(*b)),
        J::Number(n) => n.as_f64().map(ValueRef::Number),
        J::String(s) => Some(ValueRef::String(s)),
        J::Array(a) => Some(ValueRef::Array(ListRef::Json(a))),
        J::Null | J::Object(_) => None,
    }
}

#[cfg(feature = "json")]
impl Value {
    /// `None` for `null` and objects; arrays keep only their string elements.
    pub fn from_json(v: &serde_json::Value) -> Option<Value> {
        use serde_json::Value as J;
        Some(match v {
            J::Bool(b) => Value::Bool(*b),
            J::Number(n) => Value::Number(n.as_f64()?),
            J::String(s) => Value::String(s.clone()),
            J::Array(a) => Value::Array(
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect(),
            ),
            J::Null | J::Object(_) => return None,
        })
    }
}

/// Converts a flat JSON object into an owned context, dropping undefined entries.
#[cfg(feature = "json")]
pub fn context_from_json(
    obj: &serde_json::Map<String, serde_json::Value>,
) -> HashMap<String, Value> {
    obj.iter()
        .filter_map(|(k, v)| Some((k.clone(), Value::from_json(v)?)))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Op {
    /// Push the context value of `keys[i]` (or undefined).
    Key(u32),
    Const(u32),
    Not,
    /// Replace the top with its truthiness.
    Truthy,
    /// If the top is falsy, replace it with `false` and jump; else pop it.
    JumpIfFalse(u32),
    /// If the top is truthy, replace it with `true` and jump; else pop it.
    JumpIfTrue(u32),
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    NotIn,
    /// Replace the top with whether it matches `regexes[i]`.
    Match(u32),
}

/// A compiled when-clause.
#[derive(Debug, Clone)]
pub struct Program {
    source: String,
    ops: Vec<Op>,
    keys: Vec<String>,
    consts: Vec<Value>,
    regexes: Vec<Regex>,
    max_depth: usize,
}

/// Compiles a when-clause. Regexes are compiled here, once.
pub fn compile(src: &str) -> Result<Program, WhenError> {
    compile::compile(src)
}

#[derive(Clone, Copy)]
enum Val<'a> {
    Undef,
    Bool(bool),
    Num(f64),
    Str(&'a str),
    List(ListRef<'a>),
}

impl<'a> From<Option<ValueRef<'a>>> for Val<'a> {
    fn from(v: Option<ValueRef<'a>>) -> Self {
        match v {
            None => Val::Undef,
            Some(ValueRef::Bool(b)) => Val::Bool(b),
            Some(ValueRef::Number(n)) => Val::Num(n),
            Some(ValueRef::String(s)) => Val::Str(s),
            Some(ValueRef::Array(a)) => Val::List(a),
        }
    }
}

impl Val<'_> {
    fn truthy(self) -> bool {
        match self {
            Val::Undef => false,
            Val::Bool(b) => b,
            Val::Num(n) => n != 0.0 && !n.is_nan(),
            Val::Str(s) => !s.is_empty(),
            Val::List(l) => !l.is_empty(),
        }
    }

    /// `None` when either side is undefined.
    fn equals(self, o: Val<'_>) -> Option<bool> {
        Some(match (self, o) {
            (Val::Undef, _) | (_, Val::Undef) => return None,
            (Val::Bool(a), Val::Bool(b)) => a == b,
            (Val::Num(a), Val::Num(b)) => a == b,
            (Val::Str(a), Val::Str(b)) => a == b,
            (Val::List(a), Val::List(b)) => a.eq(b),
            _ => false,
        })
    }

    fn order(self, o: Val<'_>) -> Option<std::cmp::Ordering> {
        match (self, o) {
            (Val::Num(a), Val::Num(b)) => a.partial_cmp(&b),
            (Val::Str(a), Val::Str(b)) => Some(a.cmp(b)),
            _ => None,
        }
    }

    fn is_in(self, o: Val<'_>) -> bool {
        match (self, o) {
            (Val::Str(s), Val::List(l)) => l.contains(s),
            _ => false,
        }
    }
}

/// Stack slots evaluated without touching the heap; deeper programs allocate.
const INLINE_STACK: usize = 16;

impl Program {
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Every context key the clause reads, deduplicated, in order of first use.
    /// Callers re-evaluate only when one of these changes.
    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    pub fn eval(&self, ctx: &dyn Context) -> bool {
        if self.max_depth <= INLINE_STACK {
            self.run(ctx, &mut [Val::Undef; INLINE_STACK])
        } else {
            self.run(ctx, &mut vec![Val::Undef; self.max_depth])
        }
    }

    fn run<'a>(&'a self, ctx: &'a dyn Context, stack: &mut [Val<'a>]) -> bool {
        use std::cmp::Ordering::*;
        let mut sp = 0;
        let mut pc = 0;
        while let Some(&op) = self.ops.get(pc) {
            pc += 1;
            match op {
                Op::Key(i) => {
                    stack[sp] = ctx.get(&self.keys[i as usize]).into();
                    sp += 1;
                }
                Op::Const(i) => {
                    stack[sp] = Some(self.consts[i as usize].as_ref()).into();
                    sp += 1;
                }
                Op::Not => stack[sp - 1] = Val::Bool(!stack[sp - 1].truthy()),
                Op::Truthy => stack[sp - 1] = Val::Bool(stack[sp - 1].truthy()),
                Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => {
                    let want = matches!(op, Op::JumpIfTrue(_));
                    if stack[sp - 1].truthy() == want {
                        stack[sp - 1] = Val::Bool(want);
                        pc = t as usize;
                    } else {
                        sp -= 1;
                    }
                }
                Op::Match(i) => {
                    let m = match stack[sp - 1] {
                        Val::Str(s) => self.regexes[i as usize].is_match(s),
                        _ => false,
                    };
                    stack[sp - 1] = Val::Bool(m);
                }
                _ => {
                    sp -= 1;
                    let (a, b) = (stack[sp - 1], stack[sp]);
                    let r = match op {
                        Op::Eq => a.equals(b) == Some(true),
                        Op::Ne => a.equals(b) != Some(true),
                        Op::Lt => a.order(b) == Some(Less),
                        Op::Le => matches!(a.order(b), Some(Less | Equal)),
                        Op::Gt => a.order(b) == Some(Greater),
                        Op::Ge => matches!(a.order(b), Some(Greater | Equal)),
                        Op::In => a.is_in(b),
                        Op::NotIn => !a.is_in(b),
                        _ => unreachable!(),
                    };
                    stack[sp - 1] = Val::Bool(r);
                }
            }
        }
        debug_assert_eq!(sp, 1);
        stack[0].truthy()
    }
}

#[cfg(test)]
mod tests;
