package js_sandbox

// The parts of QuickJS-NG (vendor/quickjs-ng/quickjs.h) and guard.c this package calls, from
// build/libquickjs.a (scripts/build-quickjs.sh). JSValue is the 64-bit layout: Deckhand has no
// 32-bit build, and NaN boxing is the engine's 32-bit one.

import "core:c"

#assert(size_of(rawptr) == 8)

when ODIN_OS == .Linux {
	foreign import quickjs {"../../build/libquickjs.a", "system:m", "system:pthread"}
} else {
	foreign import quickjs "../../build/libquickjs.a"
}

@(private)
Guard :: struct {} // guard.c's DhVm
@(private)
Runtime :: struct {}
@(private)
Context :: struct {}

@(private)
Value :: struct {
	u:   u64,
	tag: i64,
}

@(private)
TAG_UNDEFINED :: 3
@(private)
TAG_EXCEPTION :: 6
@(private)
TAG_STRING :: -7
@(private)
TAG_STRING_ROPE :: -6
@(private)
UNDEFINED :: Value{0, TAG_UNDEFINED}

@(private)
EVAL_GLOBAL :: c.int(0)
@(private)
EVAL_MODULE :: c.int(1)
@(private)
EVAL_COMPILE_ONLY :: c.int(1 << 5)

@(private)
Promise_State :: enum c.int {
	Not_A_Promise = -1,
	Pending       = 0,
	Fulfilled,
	Rejected,
}

@(private)
Interrupt_Proc :: #type proc "c" (ctx: ^Context, ud: rawptr) -> c.int
@(private)
Function_Proc :: #type proc "c" (ctx: ^Context, this: Value, argc: c.int, argv: [^]Value) -> Value
@(private)
Rejection_Proc :: #type proc "c" (ctx: ^Context, promise, reason: Value, is_handled: bool, ud: rawptr)

@(private, default_calling_convention = "c")
foreign quickjs {
	dh_js_new :: proc(mem_limit, stack_size: c.size_t, interrupt: Interrupt_Proc, ud: rawptr) -> ^Guard ---
	dh_js_run :: proc(g: ^Guard, fn: proc "c" (ud: rawptr), ud: rawptr) -> bool ---
	dh_js_free :: proc(g: ^Guard) -> c.size_t ---
	dh_js_context :: proc(g: ^Guard) -> ^Context ---
	dh_js_runtime :: proc(g: ^Guard) -> ^Runtime ---
	dh_js_peak :: proc(g: ^Guard) -> c.size_t ---

	JS_UpdateStackTop :: proc(rt: ^Runtime) ---
	JS_SetContextOpaque :: proc(ctx: ^Context, ud: rawptr) ---
	JS_GetContextOpaque :: proc(ctx: ^Context) -> rawptr ---
	JS_SetHostPromiseRejectionTracker :: proc(rt: ^Runtime, cb: Rejection_Proc, ud: rawptr) ---
	JS_ExecutePendingJob :: proc(rt: ^Runtime, ctx: ^^Context) -> c.int ---

	JS_DupValue :: proc(ctx: ^Context, v: Value) -> Value ---
	JS_FreeValue :: proc(ctx: ^Context, v: Value) ---
	JS_Eval :: proc(ctx: ^Context, input: cstring, input_len: c.size_t, filename: cstring, flags: c.int) -> Value ---
	JS_EvalFunction :: proc(ctx: ^Context, fn: Value) -> Value ---
	JS_ResolveModule :: proc(ctx: ^Context, module: Value) -> c.int ---
	JS_Call :: proc(ctx: ^Context, fn, this: Value, argc: c.int, argv: [^]Value) -> Value ---
	JS_NewCFunction2 :: proc(ctx: ^Context, fn: Function_Proc, name: cstring, length, kind, magic: c.int) -> Value ---

	JS_GetException :: proc(ctx: ^Context) -> Value ---
	JS_Throw :: proc(ctx: ^Context, v: Value) -> Value ---
	JS_NewError :: proc(ctx: ^Context) -> Value ---
	JS_IsError :: proc(v: Value) -> bool ---
	JS_PromiseState :: proc(ctx: ^Context, promise: Value) -> Promise_State ---
	JS_PromiseResult :: proc(ctx: ^Context, promise: Value) -> Value ---

	JS_NewObject :: proc(ctx: ^Context) -> Value ---
	JS_GetPropertyStr :: proc(ctx: ^Context, obj: Value, name: cstring) -> Value ---
	JS_SetPropertyStr :: proc(ctx: ^Context, obj: Value, name: cstring, v: Value) -> c.int ---
	JS_NewStringLen :: proc(ctx: ^Context, s: [^]u8, len: c.size_t) -> Value ---
	JS_ToCStringLen2 :: proc(ctx: ^Context, len: ^c.size_t, v: Value, cesu8: bool) -> [^]u8 ---
	JS_FreeCString :: proc(ctx: ^Context, s: [^]u8) ---
	JS_ToBool :: proc(ctx: ^Context, v: Value) -> c.int ---
	JS_ToInt32 :: proc(ctx: ^Context, out: ^i32, v: Value) -> c.int ---
	JS_ParseJSON :: proc(ctx: ^Context, buf: cstring, len: c.size_t, filename: cstring) -> Value ---
	JS_JSONStringify :: proc(ctx: ^Context, v, replacer, space: Value) -> Value ---
}
