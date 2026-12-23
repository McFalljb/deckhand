//! DECKHAND: `fetch`, without a client behind it. The window grants no script the network, so every
//! request was refused here, before one was made: this is that refusal, and there is nothing else.

use crate::engine::quickjs::js_error;
use rquickjs::{
    Ctx, Object, Result,
    function::{Func, Opt},
};

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    ctx.globals().set("fetch", Func::from(fetch))
}

fn fetch<'js>(ctx: Ctx<'js>, url: String, options: Opt<Option<Object<'js>>>) -> Result<()> {
    let url = url::Url::parse(&url)
        .map_err(|error| js_error::type_error(&ctx, &format!("invalid fetch URL: {error}")))?;
    let method = match options.0.flatten() {
        Some(options) => options.get::<_, Option<String>>("method")?,
        None => None,
    };
    let method = method.map_or("GET".to_owned(), |method| method.to_ascii_uppercase());
    Err(js_error::type_error(
        &ctx,
        &format!("HTTP request {method} {url} is not granted: the window gives scripts no network"),
    ))
}
