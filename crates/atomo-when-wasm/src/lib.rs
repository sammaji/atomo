//! `atomo-when` for the shell, so both sides run one engine: a raw C ABI over
//! wasm32-unknown-unknown, no wasm-bindgen, no imports. `packages/when` is the
//! TypeScript side.
//!
//! The module is single-threaded and stateful: it owns a table of compiled
//! programs (addressed by `i32` handles) and one context. Strings cross the
//! boundary as UTF-8 in guest memory: the host `alloc`s, writes, calls, then
//! `dealloc`s. Exports (all `extern "C"`):
//!
//! | export | returns |
//! |---|---|
//! | `alloc(len) -> ptr`, `dealloc(ptr, len)` | guest buffers |
//! | `compile(ptr, len) -> i32` | handle ≥ 0, or -1 (see `last_error_*`) |
//! | `drop_program(h) -> i32` | 0, or -1 for a bad handle |
//! | `program_keys(h) -> i32` | byte length of the `\n`-joined keys at `keys_ptr()`, or -1 |
//! | `set_context(ptr, len) -> i32` | replaces the context with a flat JSON object; 0 or -1 |
//! | `patch_context(ptr, len) -> i32` | merges a flat JSON object (`null` deletes); 0 or -1 |
//! | `eval(h) -> i32` | 0/1, or -1 for a bad handle |
//! | `eval_many(handles: *const u32, n, out: *mut u8) -> i32` | writes 0/1 per handle (bad handles: 0); returns -1 if any handle was bad |
//! | `last_error_ptr()`, `last_error_len()`, `last_error_position() -> i32` | message of the last failure; position is a byte offset, -1 if none |
//!
//! Pointers into guest memory are invalidated when memory grows: re-read
//! `memory.buffer` after every call.
//!
//! The safe [`Engine`] carries all the logic so it is tested natively; the
//! exports are compiled only for wasm32.

use std::collections::HashMap;

use atomo_when::{compile, context_from_json, Program, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineError {
    pub message: String,
    /// Byte offset into the source for syntax errors.
    pub position: Option<usize>,
}

impl EngineError {
    fn msg(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            position: None,
        }
    }
}

#[derive(Default)]
pub struct Engine {
    programs: Vec<Option<Program>>,
    free: Vec<u32>,
    context: HashMap<String, Value>,
}

impl Engine {
    pub fn compile(&mut self, src: &str) -> Result<u32, EngineError> {
        let p = compile(src).map_err(|e| EngineError {
            message: e.message,
            position: Some(e.position),
        })?;
        Ok(match self.free.pop() {
            Some(h) => {
                self.programs[h as usize] = Some(p);
                h
            }
            None => {
                self.programs.push(Some(p));
                self.programs.len() as u32 - 1
            }
        })
    }

    pub fn program(&self, h: u32) -> Option<&Program> {
        self.programs.get(h as usize)?.as_ref()
    }

    pub fn drop_program(&mut self, h: u32) -> bool {
        match self.programs.get_mut(h as usize) {
            Some(slot @ Some(_)) => {
                *slot = None;
                self.free.push(h);
                true
            }
            _ => false,
        }
    }

    pub fn set_context(&mut self, json: &str) -> Result<(), EngineError> {
        self.context = context_from_json(&parse_object(json)?);
        Ok(())
    }

    pub fn patch_context(&mut self, json: &str) -> Result<(), EngineError> {
        for (k, v) in parse_object(json)? {
            match Value::from_json(&v) {
                Some(v) => self.context.insert(k, v),
                None => self.context.remove(&k),
            };
        }
        Ok(())
    }

    pub fn eval(&self, h: u32) -> Option<bool> {
        Some(self.program(h)?.eval(&self.context))
    }
}

fn parse_object(json: &str) -> Result<serde_json::Map<String, serde_json::Value>, EngineError> {
    match serde_json::from_str(json) {
        Ok(serde_json::Value::Object(m)) => Ok(m),
        Ok(_) => Err(EngineError::msg("context must be a JSON object")),
        Err(e) => Err(EngineError::msg(format!("invalid context JSON: {e}"))),
    }
}

#[cfg(target_arch = "wasm32")]
mod exports {
    use std::alloc::{alloc as raw_alloc, dealloc as raw_dealloc, Layout};
    use std::cell::RefCell;

    use super::{Engine, EngineError};

    struct State {
        engine: Engine,
        error: String,
        error_position: i32,
        keys: String,
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State {
            engine: Engine::default(),
            error: String::new(),
            error_position: -1,
            keys: String::new(),
        });
    }

    fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
        STATE.with(|s| f(&mut s.borrow_mut()))
    }

    fn fail(s: &mut State, e: EngineError) -> i32 {
        s.error = e.message;
        s.error_position = e.position.map_or(-1, |p| p as i32);
        -1
    }

    /// # Safety
    /// `ptr..ptr+len` must be guest memory from `alloc` holding the host's bytes.
    unsafe fn str_at<'a>(ptr: *const u8, len: usize) -> Result<&'a str, EngineError> {
        if len == 0 {
            return Ok("");
        }
        std::str::from_utf8(std::slice::from_raw_parts(ptr, len))
            .map_err(|_| EngineError::msg("input is not valid UTF-8"))
    }

    #[no_mangle]
    pub extern "C" fn alloc(len: usize) -> *mut u8 {
        if len == 0 {
            return std::ptr::NonNull::dangling().as_ptr();
        }
        unsafe { raw_alloc(Layout::from_size_align_unchecked(len, 1)) }
    }

    /// # Safety
    /// `ptr`/`len` must come from a matching `alloc`.
    #[no_mangle]
    pub unsafe extern "C" fn dealloc(ptr: *mut u8, len: usize) {
        if len != 0 {
            raw_dealloc(ptr, Layout::from_size_align_unchecked(len, 1));
        }
    }

    /// # Safety
    /// See [`str_at`].
    #[no_mangle]
    pub unsafe extern "C" fn compile(ptr: *const u8, len: usize) -> i32 {
        with(
            |s| match str_at(ptr, len).and_then(|src| s.engine.compile(src)) {
                Ok(h) => h as i32,
                Err(e) => fail(s, e),
            },
        )
    }

    #[no_mangle]
    pub extern "C" fn drop_program(h: u32) -> i32 {
        with(|s| if s.engine.drop_program(h) { 0 } else { -1 })
    }

    #[no_mangle]
    pub extern "C" fn program_keys(h: u32) -> i32 {
        with(|s| match s.engine.program(h) {
            Some(p) => {
                s.keys = p.keys().join("\n");
                s.keys.len() as i32
            }
            None => -1,
        })
    }

    #[no_mangle]
    pub extern "C" fn keys_ptr() -> *const u8 {
        with(|s| s.keys.as_ptr())
    }

    /// # Safety
    /// See [`str_at`].
    #[no_mangle]
    pub unsafe extern "C" fn set_context(ptr: *const u8, len: usize) -> i32 {
        with(
            |s| match str_at(ptr, len).and_then(|j| s.engine.set_context(j)) {
                Ok(()) => 0,
                Err(e) => fail(s, e),
            },
        )
    }

    /// # Safety
    /// See [`str_at`].
    #[no_mangle]
    pub unsafe extern "C" fn patch_context(ptr: *const u8, len: usize) -> i32 {
        with(
            |s| match str_at(ptr, len).and_then(|j| s.engine.patch_context(j)) {
                Ok(()) => 0,
                Err(e) => fail(s, e),
            },
        )
    }

    #[no_mangle]
    pub extern "C" fn eval(h: u32) -> i32 {
        with(|s| s.engine.eval(h).map_or(-1, i32::from))
    }

    /// # Safety
    /// `handles` must hold `n` u32s and `out` must have room for `n` bytes.
    #[no_mangle]
    pub unsafe extern "C" fn eval_many(handles: *const u32, n: usize, out: *mut u8) -> i32 {
        if n == 0 {
            return 0;
        }
        let handles = std::slice::from_raw_parts(handles, n);
        let out = std::slice::from_raw_parts_mut(out, n);
        with(|s| {
            let mut status = 0;
            for (h, o) in handles.iter().zip(out.iter_mut()) {
                *o = match s.engine.eval(*h) {
                    Some(b) => b as u8,
                    None => {
                        status = -1;
                        0
                    }
                };
            }
            status
        })
    }

    #[no_mangle]
    pub extern "C" fn last_error_ptr() -> *const u8 {
        with(|s| s.error.as_ptr())
    }

    #[no_mangle]
    pub extern "C" fn last_error_len() -> usize {
        with(|s| s.error.len())
    }

    #[no_mangle]
    pub extern "C" fn last_error_position() -> i32 {
        with(|s| s.error_position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_are_reused_after_drop() {
        let mut e = Engine::default();
        let a = e.compile("a").unwrap();
        let b = e.compile("b").unwrap();
        assert_ne!(a, b);
        assert!(e.drop_program(a));
        assert!(!e.drop_program(a));
        assert_eq!(e.eval(a), None);
        assert_eq!(e.compile("c").unwrap(), a);
        assert_eq!(e.eval(99), None);
    }

    #[test]
    fn context_set_and_patch() {
        let mut e = Engine::default();
        let h = e.compile("a == 1 && 'x' in b").unwrap();
        e.set_context(r#"{"a": 1, "b": ["x"]}"#).unwrap();
        assert_eq!(e.eval(h), Some(true));
        e.patch_context(r#"{"a": null}"#).unwrap();
        assert_eq!(e.eval(h), Some(false));
        e.patch_context(r#"{"a": 1}"#).unwrap();
        assert_eq!(e.eval(h), Some(true));
        e.set_context("{}").unwrap();
        assert_eq!(e.eval(h), Some(false));
        assert!(e.set_context("[1]").is_err());
        assert!(e.set_context("{").is_err());
    }

    #[test]
    fn syntax_errors_carry_position() {
        let mut e = Engine::default();
        let err = e.compile("a &&").unwrap_err();
        assert_eq!(err.position, Some(4));
    }
}
