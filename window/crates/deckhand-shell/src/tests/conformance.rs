//! `src/js_sandbox/conformance_fixture.js` on this window's engine: the same answers as QuickJS-NG
//! gives in `js_sandbox_test.odin`, which this follows step by step.

use std::{cell::RefCell, rc::Rc};

use rquickjs::{CatchResultExt, Context, Ctx, Function, Module, Object, Value as Js};
use rquickjs_jit::JitRuntime;
use serde_json::{Value, json};

const PRELUDE: &str = include_str!("../../../../../src/js_sandbox/prelude.js");
const FIXTURE: &str = include_str!("../../../../../src/js_sandbox/conformance_fixture.js");

/// The host the fixture asks for.
fn answer(command: &str) -> String {
    let command: Value = serde_json::from_str(command).unwrap();
    let ok = |data: Value| json!({ "ok": true, "data": data }).to_string();
    match command["type"].as_str().unwrap() {
        "get_state" => ok(json!({ "version": 7, "sessions": [{ "id": 1, "name": "é ✓" }] })),
        "mod_register_action" if command["action_id"] == "aliased" => ok(json!({ "actions": ["menu.one", "menu.two"] })),
        "mod_register_action" => ok(json!({ "actions": [command["action_id"]] })),
        "mod_exec" => ok(json!({ "exec_id": 41 })),
        "mod_ui_prompt" if command["kind"] == "pick" => ok(json!({ "ok": true, "value": "b" })),
        "mod_ui_prompt" => ok(json!({ "ok": false, "reason": "cancelled" })),
        "echo" => ok(command),
        _ => json!({ "ok": false, "error": "refused" }).to_string(),
    }
}

/// Runs every job, and says what the engine reports as rejected without a handler.
fn drain(runtime: &JitRuntime, rejected: &Rc<RefCell<Vec<String>>>) -> Option<String> {
    while runtime.is_job_pending() {
        runtime.execute_pending_job().ok();
    }
    rejected.borrow_mut().drain(..).next()
}

#[test]
fn conformance_fixture_passes_on_quickjs_jit() {
    let runtime = JitRuntime::builder().build().unwrap();
    // as the sandbox's; the engine built without optimization takes several times as much for a call
    runtime.set_max_stack_size(if cfg!(debug_assertions) { 3 << 19 } else { 256 << 10 });
    let context = Context::full(&runtime).unwrap();
    let (commands, logs) = (Rc::<RefCell<Vec<String>>>::default(), Rc::<RefCell<Vec<String>>>::default());
    let rejected = Rc::<RefCell<Vec<String>>>::default();
    // reported when it stays unhandled: a rejection handled later is taken back
    let track = rejected.clone();
    runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, reason, handled| {
        let text = shown(reason);
        if handled { track.borrow_mut().retain(|one| *one != text) } else { track.borrow_mut().push(text) }
    })));

    context.with(|ctx| {
        let host = Object::new(ctx.clone()).unwrap();
        let (sent, lines) = (commands.clone(), logs.clone());
        let call = Function::new(ctx.clone(), move |command: String| {
            sent.borrow_mut().push(command.clone());
            answer(&command)
        });
        host.set("call", call.unwrap()).unwrap();
        host.set("log", Function::new(ctx.clone(), move |line: String| lines.borrow_mut().push(line)).unwrap()).unwrap();
        let options = ctx.json_parse(r#"{"mode":"mod","args":[],"events":["tab.*","session.idle","check","throws","rejects"]}"#).unwrap();
        let start: Function = ctx.eval(PRELUDE).catch(&ctx).unwrap();
        let driver: Object = start.call((host, options)).catch(&ctx).unwrap();
        ctx.globals().set("__driver", driver).unwrap();
        let loaded = Module::evaluate(ctx.clone(), "m/worker/main.js", FIXTURE).catch(&ctx).unwrap();
        ctx.globals().set("__loaded", loaded).unwrap();
    });
    assert_eq!(drain(&runtime, &rejected), None, "the load");
    let state: String = context.with(|ctx| {
        ctx.eval::<(), _>("globalThis.__state = 'pending'; __loaded.then(() => { __state = 'loaded'; }, (e) => { __state = String(e); });").unwrap();
        while ctx.execute_pending_job() {}
        ctx.globals().get("__state").unwrap()
    });
    assert_eq!(state, "loaded");
    context.with(|ctx| ctx.eval::<(), _>("__driver.loaded()").unwrap());

    for (name, event, action, fails) in [
        ("tab.opened", r#"{"n":1}"#, "", ""),
        ("tab.closed", r#"{"n":2}"#, "", ""),
        ("session.idle", r#"{"n":3}"#, "", ""),
        ("mod.action", r#"{"action_id":"menu.two"}"#, "menu.two", ""),
        ("mod.exec.done", r#"{"exec_id":41,"code":0,"stdout":"out"}"#, "", ""),
        ("throws", "{}", "", "TypeError: thrown on purpose"),
        ("rejects", "{}", "", "Error: rejected on purpose"),
        ("check", "{}", "", ""),
    ] {
        let ran = dispatch(&context, name, event, action);
        let after = drain(&runtime, &rejected);
        let error = ran.as_ref().err().cloned().or(after).unwrap_or_default();
        assert!(if fails.is_empty() { error.is_empty() } else { error.starts_with(fails) }, "{name}: {error}");
        assert!(ran.is_ok_and(|ran| ran > 0) || name == "throws", "{name} ran");
        if name == "throws" {
            assert!(error.contains("m/worker/main.js:"), "where it was thrown: {error}");
        }
    }
    assert_eq!(*logs.borrow(), ["logged\t{\"a\":1}\t2", "conformance: ok"]);
    let all = commands.borrow().join("\n");
    for want in [
        r#"{"type":"mod_register_action","action_id":"own","title":"Own","subtitle":"Mine"}"#,
        r#"{"type":"mod_exec","argv":["git","status","1"],"cwd":"/w","timeout_s":9}"#,
        r#"{"type":"mod_ui_prompt","kind":"pick","prompt":"Which?","items":["a","b"]}"#,
        r#"{"type":"notify_post","title":"hello"}"#,
    ] {
        assert!(all.contains(want), "{want} in:\n{all}");
    }
    assert_eq!(dispatch(&context, "job.finished", "{}", ""), Ok(0), "an event nobody listens for");
}

fn dispatch(context: &Context, name: &str, event: &str, action: &str) -> Result<i32, String> {
    context.with(|ctx| {
        let driver: Object = ctx.globals().get("__driver").unwrap();
        let dispatch: Function = driver.get("dispatch").unwrap();
        dispatch.call::<_, i32>((name, ctx.json_parse(event).unwrap(), action)).catch(&ctx).map_err(|error| match error {
            rquickjs::CaughtError::Value(value) => shown(value),
            rquickjs::CaughtError::Exception(error) => shown(error.into_value()),
            rquickjs::CaughtError::Error(error) => error.to_string(),
        })
    })
}

/// An error as `String(error)`, then its stack.
fn shown(value: Js) -> String {
    let ctx: Ctx = value.ctx().clone();
    let show: Function = ctx.eval("(e) => (e instanceof Error ? `${e}\\n${e.stack}` : String(e))").unwrap();
    show.call((value,)).unwrap()
}
