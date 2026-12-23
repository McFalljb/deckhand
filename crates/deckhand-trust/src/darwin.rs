//! The designated-requirement checks on macOS (src/trust/code_darwin.odin): our own signature
//! (SecCodeCopySelf), and a peer's code by its audit token (SecCodeCopyGuestWithAttributes, then
//! SecCodeCheckValidity(kSecCSStrictValidate) against peer_requirement), with the kernel's
//! code-signing flags for that exact image (csops_audittoken).

use std::ffi::{c_char, c_int, c_long, c_void};
use std::sync::OnceLock;

use super::{AuditToken, CodeCheck, Decision, OwnSignature, mode_of_signature, peer_code_allowed, peer_requirement};

type CFTypeRef = *const c_void;
type CFIndex = c_long;
type CFTypeID = usize;
type OSStatus = i32;

#[repr(C)]
struct CFDictionaryCallBacks {
    _private: [u8; 0],
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: CFDictionaryCallBacks;
    static kCFTypeDictionaryValueCallBacks: CFDictionaryCallBacks;
    fn CFRelease(x: CFTypeRef);
    fn CFGetTypeID(x: CFTypeRef) -> CFTypeID;
    fn CFStringGetTypeID() -> CFTypeID;
    fn CFNumberGetTypeID() -> CFTypeID;
    fn CFArrayGetTypeID() -> CFTypeID;
    fn CFDictionaryGetTypeID() -> CFTypeID;
    fn CFDictionaryGetValue(d: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFDictionaryCreate(alloc: CFTypeRef, keys: *const CFTypeRef, values: *const CFTypeRef, n: CFIndex, kcb: *const CFDictionaryCallBacks, vcb: *const CFDictionaryCallBacks) -> CFTypeRef;
    fn CFDataCreate(alloc: CFTypeRef, bytes: *const u8, n: CFIndex) -> CFTypeRef;
    fn CFDataGetLength(d: CFTypeRef) -> CFIndex;
    fn CFDataGetBytePtr(d: CFTypeRef) -> *const u8;
    fn CFArrayGetCount(a: CFTypeRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(a: CFTypeRef, i: CFIndex) -> CFTypeRef;
    fn CFNumberGetValue(n: CFTypeRef, kind: CFIndex, out: *mut c_void) -> u8;
    fn CFStringCreateWithBytes(alloc: CFTypeRef, bytes: *const u8, n: CFIndex, encoding: u32, external: u8) -> CFTypeRef;
    fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, size: CFIndex, encoding: u32) -> u8;
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecCodeInfoIdentifier: CFTypeRef;
    static kSecCodeInfoFlags: CFTypeRef;
    static kSecCodeInfoCertificates: CFTypeRef;
    static kSecCodeInfoTeamIdentifier: CFTypeRef;
    static kSecCodeInfoPList: CFTypeRef;
    static kSecGuestAttributeAudit: CFTypeRef;
    fn SecCodeCopySelf(flags: u32, out: *mut CFTypeRef) -> OSStatus;
    fn SecCodeCopySigningInformation(code: CFTypeRef, flags: u32, info: *mut CFTypeRef) -> OSStatus;
    fn SecCodeCopyGuestWithAttributes(host: CFTypeRef, attrs: CFTypeRef, flags: u32, guest: *mut CFTypeRef) -> OSStatus;
    fn SecCodeCheckValidity(code: CFTypeRef, flags: u32, req: CFTypeRef) -> OSStatus;
    fn SecRequirementCreateWithString(text: CFTypeRef, flags: u32, req: *mut CFTypeRef) -> OSStatus;
    fn SecCertificateCopyData(cert: CFTypeRef) -> CFTypeRef;
}

unsafe extern "C" {
    fn csops_audittoken(pid: c_int, ops: u32, buf: *mut c_void, size: usize, token: *mut AuditToken) -> c_int;
}

const ERR_SEC_CS_NO_SUCH_CODE: OSStatus = -67065; // the token's process exec'd since, or exited
const ERR_SEC_CS_REQ_FAILED: OSStatus = -67050; // valid, but not what the requirement asks
const K_SEC_CODE_SIGNATURE_ADHOC: i64 = 0x0002;
const K_CF_NUMBER_SINT64_TYPE: CFIndex = 4;
const K_SEC_CS_SIGNING_INFORMATION: u32 = 1 << 1;
const K_SEC_CS_STRICT_VALIDATE: u32 = 1 << 4;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const CS_OPS_STATUS: u32 = 0;

/// A CF object we own (released on drop).
struct Owned(CFTypeRef);

impl Owned {
    fn new(r: CFTypeRef) -> Option<Owned> {
        (!r.is_null()).then_some(Owned(r))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: self.0 is a non-null CF object this wrapper owns one reference to.
        unsafe { CFRelease(self.0) }
    }
}

/// A CFString's UTF-8 ("" if v is not a string).
fn cf_string(v: CFTypeRef) -> String {
    // SAFETY: v is null or a live CF object; the buffer is sized as passed.
    unsafe {
        if v.is_null() || CFGetTypeID(v) != CFStringGetTypeID() {
            return String::new();
        }
        let mut buf = [0 as c_char; 1024];
        if CFStringGetCString(v, buf.as_mut_ptr(), buf.len() as CFIndex, K_CF_STRING_ENCODING_UTF8) == 0 {
            return String::new();
        }
        std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
    }
}

fn cf_string_make(s: &str) -> Option<Owned> {
    // SAFETY: the bytes and length describe s.
    Owned::new(unsafe { CFStringCreateWithBytes(std::ptr::null(), s.as_ptr(), s.len() as CFIndex, K_CF_STRING_ENCODING_UTF8, 0) })
}

fn requirement_make(text: &str) -> Option<Owned> {
    let s = cf_string_make(text)?;
    let mut req: CFTypeRef = std::ptr::null();
    // SAFETY: s is a live CFString; req is written on success.
    if unsafe { SecRequirementCreateWithString(s.0, 0, &mut req) } != 0 {
        return None;
    }
    Owned::new(req)
}

fn kernel_flags(tok: &AuditToken) -> Option<u32> {
    let mut t = *tok;
    let mut flags: u32 = 0;
    // SAFETY: flags is a writable u32 of the size passed; t is a valid audit token.
    let rc = unsafe { csops_audittoken(tok.val[5] as c_int, CS_OPS_STATUS, (&mut flags as *mut u32).cast(), 4, &mut t) };
    (rc == 0).then_some(flags)
}

/// Our own signature and its mode (§5.4), read once per process.
pub fn own_signature() -> OwnSignature {
    static OWN: OnceLock<OwnSignature> = OnceLock::new();
    OWN.get_or_init(own_signature_read).clone()
}

fn own_signature_read() -> OwnSignature {
    // SAFETY: every CF object below is checked for null and type before use, and released by Owned.
    unsafe {
        let mut code: CFTypeRef = std::ptr::null();
        if SecCodeCopySelf(0, &mut code) != 0 {
            return OwnSignature::default();
        }
        let Some(code) = Owned::new(code) else { return OwnSignature::default() };
        let mut info: CFTypeRef = std::ptr::null();
        if SecCodeCopySigningInformation(code.0, K_SEC_CS_SIGNING_INFORMATION, &mut info) != 0 {
            return OwnSignature::default();
        }
        let Some(info) = Owned::new(info) else { return OwnSignature::default() };
        let id = cf_string(CFDictionaryGetValue(info.0, kSecCodeInfoIdentifier));
        if id.is_empty() {
            return OwnSignature::default();
        }
        let fv = CFDictionaryGetValue(info.0, kSecCodeInfoFlags);
        let mut flags: i64 = 0;
        if fv.is_null() || CFGetTypeID(fv) != CFNumberGetTypeID() || CFNumberGetValue(fv, K_CF_NUMBER_SINT64_TYPE, (&mut flags as *mut i64).cast()) == 0 {
            return OwnSignature::default();
        }
        let adhoc = flags & K_SEC_CODE_SIGNATURE_ADHOC != 0;
        let mut leaf = String::new();
        let certs = CFDictionaryGetValue(info.0, kSecCodeInfoCertificates);
        if !adhoc
            && !certs.is_null()
            && CFGetTypeID(certs) == CFArrayGetTypeID()
            && CFArrayGetCount(certs) > 0
            && let Some(der) = Owned::new(SecCertificateCopyData(CFArrayGetValueAtIndex(certs, 0)))
        {
            let bytes = std::slice::from_raw_parts(CFDataGetBytePtr(der.0), CFDataGetLength(der.0) as usize);
            leaf = sha1_smol::Sha1::from(bytes).digest().to_string();
        }
        let team = cf_string(CFDictionaryGetValue(info.0, kSecCodeInfoTeamIdentifier));
        let apple = !adhoc && requirement_make("anchor apple generic").is_some_and(|req| SecCodeCheckValidity(code.0, 0, req.0) == 0);
        let Some(mode) = mode_of_signature(adhoc, &leaf, &team, apple) else { return OwnSignature::default() };
        OwnSignature { ok: true, mode, identifier: id, leaf_sha1: leaf, team_id: team }
    }
}

/// The code of the process a saved audit token names, checked (strict) against requirement. A
/// token from before an exec of its pid, or of a process that exited, finds no code.
fn code_check_token(tok: &AuditToken, requirement: &str) -> CodeCheck {
    let mut out = CodeCheck::default();
    // SAFETY: every CF object below is checked for null and type before use, and released by Owned.
    unsafe {
        let Some(tdata) = Owned::new(CFDataCreate(std::ptr::null(), (tok as *const AuditToken).cast(), std::mem::size_of::<AuditToken>() as CFIndex)) else {
            return out;
        };
        let keys = [kSecGuestAttributeAudit];
        let vals = [tdata.0];
        let Some(attrs) = Owned::new(CFDictionaryCreate(std::ptr::null(), keys.as_ptr(), vals.as_ptr(), 1, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks)) else {
            return out;
        };
        let mut code: CFTypeRef = std::ptr::null();
        let st = SecCodeCopyGuestWithAttributes(std::ptr::null(), attrs.0, 0, &mut code);
        let Some(code) = (st == 0).then(|| Owned::new(code)).flatten() else {
            out.status = st;
            return out;
        };
        out.found = true;
        let Some(req) = requirement_make(requirement) else {
            out.status = -1;
            return out;
        };
        out.status = SecCodeCheckValidity(code.0, K_SEC_CS_STRICT_VALIDATE, req.0);
        match out.status {
            0 => (out.valid, out.meets) = (true, true),
            ERR_SEC_CS_REQ_FAILED => out.valid = true,
            ERR_SEC_CS_NO_SUCH_CODE => {
                out.found = false; // it exec'd (or exited) between the two calls
                return out;
            }
            _ => {}
        }
        let mut info: CFTypeRef = std::ptr::null();
        if SecCodeCopySigningInformation(code.0, 0, &mut info) == 0
            && let Some(info) = Owned::new(info)
        {
            out.identifier = cf_string(CFDictionaryGetValue(info.0, kSecCodeInfoIdentifier));
            let pl = CFDictionaryGetValue(info.0, kSecCodeInfoPList);
            if !pl.is_null()
                && CFGetTypeID(pl) == CFDictionaryGetTypeID()
                && let Some(key) = cf_string_make("CFBundleShortVersionString")
            {
                out.version = cf_string(CFDictionaryGetValue(pl, key.0));
            }
        }
    }
    // the kernel's flags for that very image (the token's pidversion); none if it is gone
    match kernel_flags(tok) {
        Some(f) => out.flags = f,
        None => out.found = false,
    }
    out
}

/// The designated-requirement check of a peer, by the audit token read at connect: its code must
/// be one of ids, signed as we are.
pub fn peer_dr_check(tok: &AuditToken, ids: &[&str]) -> (Decision, CodeCheck) {
    let own = own_signature();
    let Some(req) = peer_requirement(&own, ids) else { return (Decision::NoCode, CodeCheck::default()) };
    let got = code_check_token(tok, &req);
    (peer_code_allowed(&own, ids, &got), got)
}
