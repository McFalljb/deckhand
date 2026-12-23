//! The parts of vendor/quickjs-ng/quickjs.h and src/js_sandbox/guard.c that the sandbox calls. Compiled by build.rs.

use std::ffi::{c_char, c_int, c_void};

// `Raw` is the engine's layout for 64 bits. With 32 it packs a value into one word.
const _: () = assert!(size_of::<usize>() == 8);

/// guard.c's `DhVm`.
#[repr(C)]
pub struct Guard([u8; 0]);
#[repr(C)]
pub struct Runtime([u8; 0]);
#[repr(C)]
pub struct Context([u8; 0]);

/// `JSValue`: a plain copy, which counts no reference.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Raw {
    pub data: u64,
    pub tag: i64,
}

impl Raw {
    pub const UNDEFINED: Raw = Raw { data: 0, tag: 3 };
    pub const EXCEPTION: Raw = Raw { data: 0, tag: 6 };

    pub fn is_undefined(self) -> bool {
        self.tag == Self::UNDEFINED.tag
    }

    pub fn is_exception(self) -> bool {
        self.tag == Self::EXCEPTION.tag
    }

    /// A string, in one piece or as the rope that `+` makes.
    pub fn is_string(self) -> bool {
        matches!(self.tag, -7 | -6)
    }
}

pub const EVAL_SCRIPT: c_int = 0;
/// A module, parsed and not run.
pub const EVAL_PARSE_MODULE: c_int = 1 | 1 << 5;

pub const PROMISE_PENDING: c_int = 0;
pub const PROMISE_FULFILLED: c_int = 1;

pub type OnPoll = unsafe extern "C" fn(js: *mut Context, data: *mut c_void) -> c_int;
pub type OnRejection = unsafe extern "C" fn(js: *mut Context, promise: Raw, reason: Raw, handled: bool, data: *mut c_void);
pub type Function = unsafe extern "C" fn(js: *mut Context, this: Raw, count: c_int, args: *mut Raw) -> Raw;

unsafe extern "C" {
    pub fn dh_js_new(memory: usize, stack: usize, on_poll: OnPoll, data: *mut c_void) -> *mut Guard;
    pub fn dh_js_run(guard: *mut Guard, run: unsafe extern "C" fn(*mut c_void), data: *mut c_void) -> bool;
    pub fn dh_js_free(guard: *mut Guard) -> usize;
    pub fn dh_js_context(guard: *mut Guard) -> *mut Context;
    pub fn dh_js_runtime(guard: *mut Guard) -> *mut Runtime;
    #[cfg(test)]
    pub fn dh_js_peak(guard: *mut Guard) -> usize;

    pub fn JS_UpdateStackTop(rt: *mut Runtime);
    pub fn JS_SetContextOpaque(js: *mut Context, data: *mut c_void);
    pub fn JS_GetContextOpaque(js: *mut Context) -> *mut c_void;
    pub fn JS_SetHostPromiseRejectionTracker(rt: *mut Runtime, on_rejection: OnRejection, data: *mut c_void);
    pub fn JS_ExecutePendingJob(rt: *mut Runtime, js: *mut *mut Context) -> c_int;

    pub fn JS_DupValue(js: *mut Context, value: Raw) -> Raw;
    pub fn JS_FreeValue(js: *mut Context, value: Raw);
    /// `text` ends with a NUL that `len` doesn't count.
    pub fn JS_Eval(js: *mut Context, text: *const c_char, len: usize, name: *const c_char, flags: c_int) -> Raw;
    pub fn JS_ResolveModule(js: *mut Context, module: Raw) -> c_int;
    /// Takes `module`.
    pub fn JS_EvalFunction(js: *mut Context, module: Raw) -> Raw;
    pub fn JS_Call(js: *mut Context, function: Raw, this: Raw, count: c_int, args: *mut Raw) -> Raw;
    pub fn JS_NewCFunction2(js: *mut Context, function: Function, name: *const c_char, length: c_int, kind: c_int, magic: c_int) -> Raw;

    pub fn JS_GetException(js: *mut Context) -> Raw;
    /// Takes `value`.
    pub fn JS_Throw(js: *mut Context, value: Raw) -> Raw;
    pub fn JS_NewError(js: *mut Context) -> Raw;
    pub fn JS_IsError(value: Raw) -> bool;
    pub fn JS_PromiseState(js: *mut Context, promise: Raw) -> c_int;
    pub fn JS_PromiseResult(js: *mut Context, promise: Raw) -> Raw;

    pub fn JS_NewObject(js: *mut Context) -> Raw;
    pub fn JS_GetPropertyStr(js: *mut Context, object: Raw, name: *const c_char) -> Raw;
    /// Takes `value`, also when it fails.
    pub fn JS_SetPropertyStr(js: *mut Context, object: Raw, name: *const c_char, value: Raw) -> c_int;
    pub fn JS_NewStringLen(js: *mut Context, text: *const c_char, len: usize) -> Raw;
    pub fn JS_ToCStringLen2(js: *mut Context, len: *mut usize, value: Raw, cesu8: bool) -> *const c_char;
    pub fn JS_FreeCString(js: *mut Context, text: *const c_char);
    pub fn JS_ToInt32(js: *mut Context, out: *mut i32, value: Raw) -> c_int;
    /// `text` ends with a NUL that `len` doesn't count.
    pub fn JS_ParseJSON(js: *mut Context, text: *const c_char, len: usize, name: *const c_char) -> Raw;
    pub fn JS_JSONStringify(js: *mut Context, value: Raw, replacer: Raw, space: Raw) -> Raw;
}
