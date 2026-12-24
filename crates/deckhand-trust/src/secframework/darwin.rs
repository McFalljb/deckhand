//! macOS's Security framework: our own signature (`SecCodeCopySelf`), a peer's code by its audit token
//! (`SecCodeCopyGuestWithAttributes`, then `SecCodeCheckValidity` against [`peer_requirement`]) with the kernel's flags
//! for that very program, and a file's code (`SecStaticCode…`).

use std::ffi::{c_char, c_int, c_long, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;

use super::{AuditToken, CodeCheck, CodeIdentity, Decision, OwnSignature};
use crate::kernel::code_flags;
use crate::{mode_of_signature, peer_code_allowed, peer_requirement};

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
    fn CFURLCreateFromFileSystemRepresentation(alloc: CFTypeRef, path: *const u8, n: CFIndex, is_dir: u8) -> CFTypeRef;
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
    fn SecStaticCodeCreateWithPath(url: CFTypeRef, flags: u32, code: *mut CFTypeRef) -> OSStatus;
    fn SecStaticCodeCheckValidity(code: CFTypeRef, flags: u32, req: CFTypeRef) -> OSStatus;
}

const ERR_SEC_CS_NO_SUCH_CODE: OSStatus = -67065; // the token's process exec'd since, or exited
const ERR_SEC_CS_REQ_FAILED: OSStatus = -67050; // valid, but not what the requirement asks
const K_SEC_CODE_SIGNATURE_ADHOC: i64 = 0x0002;
const K_CF_NUMBER_SINT64_TYPE: CFIndex = 4;
const K_SEC_CS_SIGNING_INFORMATION: u32 = 1 << 1;
/// Every architecture in a program, and every program in a bundle.
const K_SEC_CS_CHECK_ALL: u32 = 1 << 0 | 1 << 3;
const K_SEC_CS_STRICT_VALIDATE: u32 = 1 << 4;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

/// A CF object we own (released on drop).
struct Owned(CFTypeRef);

impl Owned {
    fn new(r: CFTypeRef) -> Option<Owned> {
        // not `then_some`: that would make one of null too, and drop it
        (!r.is_null()).then(|| Owned(r))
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

/// A CFNumber's value.
fn cf_number(v: CFTypeRef) -> Option<i64> {
    let mut number: i64 = 0;
    // SAFETY: v is null or a live CF object, and `number` is of the kind that is said.
    let is_one = unsafe { !v.is_null() && CFGetTypeID(v) == CFNumberGetTypeID() && CFNumberGetValue(v, K_CF_NUMBER_SINT64_TYPE, (&raw mut number).cast()) != 0 };
    is_one.then_some(number)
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

/// Whether this process has run a program since it was forked.
pub fn may_ask() -> bool {
    const PROC_FLAG_EXEC: u32 = 0x4000;
    // SAFETY: a proc_bsdinfo of zeros is a valid one.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdinfo>() as c_int;
    // SAFETY: `info` is writable and of the size that is said.
    let n = unsafe { libc::proc_pidinfo(std::process::id() as c_int, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    n == size && info.pbi_flags & PROC_FLAG_EXEC != 0
}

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
        let Some(flags) = cf_number(CFDictionaryGetValue(info.0, kSecCodeInfoFlags)) else { return OwnSignature::default() };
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
    match code_flags(tok) {
        Some(f) => out.flags = f,
        None => out.found = false,
    }
    out
}

pub fn check_peer(tok: &AuditToken, ids: &[&str]) -> (Decision, CodeCheck) {
    let own = own_signature();
    let Some(req) = peer_requirement(&own, ids) else { return (Decision::NoCode, CodeCheck::default()) };
    let got = code_check_token(tok, &req);
    (peer_code_allowed(&own, ids, &got), got)
}

/// The code in a file or a bundle, and what is known of its signature.
fn static_code(path: &Path) -> Option<(Owned, Owned)> {
    // the framework would cut it at a zero byte, and judge another file
    let path = Some(path.as_os_str().as_bytes()).filter(|p| !p.contains(&0))?;
    // SAFETY: every CF object below is checked for null before use, and released by Owned.
    unsafe {
        let url = Owned::new(CFURLCreateFromFileSystemRepresentation(std::ptr::null(), path.as_ptr(), path.len() as CFIndex, 0))?;
        let mut code: CFTypeRef = std::ptr::null();
        if SecStaticCodeCreateWithPath(url.0, 0, &mut code) != 0 {
            return None;
        }
        let code = Owned::new(code)?;
        let mut info: CFTypeRef = std::ptr::null();
        if SecCodeCopySigningInformation(code.0, K_SEC_CS_SIGNING_INFORMATION, &mut info) != 0 {
            return None;
        }
        Some((code, Owned::new(info)?))
    }
}

pub fn code_of_file(path: &Path) -> Option<CodeIdentity> {
    let (code, info) = static_code(path)?;
    // SAFETY: both are live CF objects of the kinds that these ask for.
    let (identifier, status) = unsafe { (cf_string(CFDictionaryGetValue(info.0, kSecCodeInfoIdentifier)), SecStaticCodeCheckValidity(code.0, K_SEC_CS_STRICT_VALIDATE, std::ptr::null())) };
    (!identifier.is_empty()).then_some(CodeIdentity { valid: status == 0, identifier })
}

pub fn check_file(path: &Path, ids: &[&str]) -> Decision {
    let own = own_signature();
    let Some(requirement) = peer_requirement(&own, ids).and_then(|text| requirement_make(&text)) else { return Decision::NoCode };
    let Some((code, info)) = static_code(path) else { return Decision::NoCode };
    // SAFETY: they are live CF objects of the kinds that these ask for.
    let (identifier, flags, status) = unsafe {
        let identifier = cf_string(CFDictionaryGetValue(info.0, kSecCodeInfoIdentifier));
        (identifier, cf_number(CFDictionaryGetValue(info.0, kSecCodeInfoFlags)), SecStaticCodeCheckValidity(code.0, K_SEC_CS_STRICT_VALIDATE | K_SEC_CS_CHECK_ALL, requirement.0))
    };
    // the flags are the kernel's own, as the file asks for them
    let got = CodeCheck { found: true, valid: [0, ERR_SEC_CS_REQ_FAILED].contains(&status), meets: status == 0, identifier, flags: flags.unwrap_or(0) as u32, status, ..Default::default() };
    peer_code_allowed(&own, ids, &got)
}
