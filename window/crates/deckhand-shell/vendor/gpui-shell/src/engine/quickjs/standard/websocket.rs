//! DECKHAND: `WebSocket`, without a client behind it: refused for the reason `fetch` is.

use crate::engine::quickjs::js_error;
use rquickjs::{
    Ctx, Object, Result,
    function::Func,
    module::{Declarations, Exports, ModuleDef},
};

pub(super) struct WebSocketModule;

impl ModuleDef for WebSocketModule {
    fn declare(declarations: &Declarations) -> Result<()> {
        declarations.declare("WebSocket")?;
        Ok(())
    }

    fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> Result<()> {
        let websocket = Object::new(ctx.clone())?;
        websocket.set("connect", Func::from(connect))?;
        exports.export("WebSocket", websocket)?;
        Ok(())
    }
}

fn connect(ctx: Ctx<'_>, url: String) -> Result<()> {
    let parsed = url::Url::parse(&url)
        .map_err(|error| js_error::type_error(&ctx, &format!("invalid WebSocket URL: {error}")))?;
    if !matches!(parsed.scheme(), "ws" | "wss") {
        return Err(js_error::type_error(
            &ctx,
            "WebSocket.connect(url) expects a ws:// or wss:// URL",
        ));
    }
    let host = parsed.host_str().unwrap_or_default();
    Err(js_error::type_error(
        &ctx,
        &format!("network access to `{host}` is not granted: the window gives scripts no network"),
    ))
}
