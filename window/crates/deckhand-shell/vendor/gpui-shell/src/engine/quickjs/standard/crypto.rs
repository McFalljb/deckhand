//! DECKHAND: `crypto`, as the declarations have it: hashes, random bytes and ids. Upstream's is all of
//! WebCrypto too (`crypto.subtle`), with every cipher and curve; nothing said that a panel has it.

use std::{cell::RefCell, rc::Rc};

use quickjs_jit_stdlib::{
    buffer::Buffer,
    encoding::{bytes_to_b64_string, bytes_to_hex_string},
    utils::bytes::ObjectBytes,
};
use rquickjs::{
    Ctx, IntoJs, Object, Result, Value,
    function::{Func, Opt, This},
    module::{Declarations, Exports, ModuleDef},
};
use sha2::digest::DynDigest;

use crate::engine::quickjs::js_error;

const NAMES: [&str; 4] = ["createHash", "getRandomValues", "randomBytes", "randomUUID"];

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let crypto = Object::new(ctx.clone())?;
    crypto.set("createHash", Func::from(create_hash))?;
    crypto.set("randomBytes", Func::from(random_bytes))?;
    crypto.set("randomUUID", Func::from(|| uuid::Uuid::new_v4().to_string()))?;
    ctx.globals().set("crypto", crypto)?;
    ctx.eval(GET_RANDOM_VALUES)
}

const GET_RANDOM_VALUES: &str = r#"
(() => {
  const { randomBytes } = crypto;
  crypto.getRandomValues = (into) => {
    if (!ArrayBuffer.isView(into) || into instanceof DataView || /^Float/.test(into[Symbol.toStringTag])) {
      throw new TypeError("getRandomValues requires an integer TypedArray");
    }
    if (into.byteLength > 65536) throw new RangeError("The requested length exceeds 65,536 bytes");
    new Uint8Array(into.buffer, into.byteOffset, into.byteLength).set(randomBytes(into.byteLength));
    return into;
  };
})();
"#;

fn random_bytes<'js>(ctx: Ctx<'js>, size: u32) -> Result<Value<'js>> {
    let mut bytes = vec![0; size as usize];
    getrandom::fill(&mut bytes)
        .map_err(|error| js_error::error(&ctx, &format!("no random bytes: {error}")))?;
    Buffer(bytes).into_js(&ctx)
}

fn create_hash<'js>(ctx: Ctx<'js>, algorithm: String) -> Result<Object<'js>> {
    let hash: Box<dyn DynDigest> = match algorithm.to_ascii_uppercase().as_str() {
        "MD5" | "MD-5" => Box::<md5::Md5>::default(),
        "SHA1" | "SHA-1" => Box::<sha1::Sha1>::default(),
        "SHA256" | "SHA-256" => Box::<sha2::Sha256>::default(),
        "SHA384" | "SHA-384" => Box::<sha2::Sha384>::default(),
        "SHA512" | "SHA-512" => Box::<sha2::Sha512>::default(),
        _ => return Err(js_error::error(&ctx, &format!("'{algorithm}' not available"))),
    };
    let hash = Rc::new(RefCell::new(Some(hash)));
    let object = Object::new(ctx)?;
    let updated = hash.clone();
    let update = move |this: This<Object<'js>>, ctx: Ctx<'js>, data: ObjectBytes<'js>| {
        if let Some(hash) = updated.borrow_mut().as_mut() {
            hash.update(data.as_bytes(&ctx)?);
        }
        Result::Ok(this.0)
    };
    object.set("update", Func::from(update))?;
    let digest = move |ctx: Ctx<'js>, encoding: Opt<String>| {
        let hash = hash.borrow_mut().take();
        let bytes = hash.ok_or_else(|| js_error::error(&ctx, "Digest already called"))?.finalize();
        match encoding.0.as_deref() {
            Some("hex") => bytes_to_hex_string(&bytes).into_js(&ctx),
            Some("base64") => bytes_to_b64_string(&bytes).into_js(&ctx),
            _ => Buffer(bytes.into_vec()).into_js(&ctx),
        }
    };
    object.set("digest", Func::from(digest))?;
    Ok(object)
}

pub(super) struct CryptoModule;

impl ModuleDef for CryptoModule {
    fn declare(declare: &Declarations) -> Result<()> {
        for name in NAMES.iter().chain(&["webcrypto", "default"]) {
            declare.declare(*name)?;
        }
        Ok(())
    }

    fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> Result<()> {
        let crypto: Object = ctx.globals().get("crypto")?;
        for name in NAMES {
            exports.export(name, crypto.get::<_, Value>(name)?)?;
        }
        exports.export("webcrypto", crypto.clone())?;
        exports.export("default", crypto)?;
        Ok(())
    }
}
