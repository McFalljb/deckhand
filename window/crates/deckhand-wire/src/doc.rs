//! Documents on the window link (src/core/doc_wire.odin): every batch a document takes goes to the
//! window as doc.patch when it shows the document, except the window's own doc_edit (acked by its
//! reply's rev).
//!
//!   {"v":1,"type":"doc.patch","doc_id":D,"rev":R,"saved_rev":S,"dirty":B,"origin_serial":"N",
//!    "ops":[{"at":A,"del":L,"ins":"…"}]}
//!
//! ops are the batch as the core applied it, on the document at rev-1 (UTF-8 byte offsets).
//! origin_serial is a decimal string (a u64). A batch too large for a frame comes with
//! `"resnap":true` and no ops: the window opens the document again.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocOp {
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub del: i64,
    #[serde(default)]
    pub ins: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocPatch {
    pub doc_id: u64,
    pub rev: u64,
    pub saved_rev: u64,
    pub dirty: bool,
    pub origin_serial: u64,
    /// no ops: open the document again
    pub resnap: bool,
    pub ops: Vec<DocOp>,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    doc_id: u64,
    #[serde(default)]
    rev: u64,
    #[serde(default)]
    saved_rev: u64,
    #[serde(default)]
    dirty: bool,
    #[serde(default)]
    origin_serial: String,
    #[serde(default)]
    resnap: bool,
    ops: Option<Vec<DocOp>>,
}

/// A link_serial as the wire carries it: a decimal u64 (at most 20 digits, no sign).
pub fn doc_serial_parse(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 20 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

impl DocPatch {
    /// doc_patch_parse: None for anything but a doc.patch with a doc id and a valid serial.
    pub fn parse(text: &str) -> Option<DocPatch> {
        let x: Raw = serde_json::from_str(text).ok()?;
        if x.kind != "doc.patch" || x.doc_id == 0 {
            return None;
        }
        let origin_serial = if x.origin_serial.is_empty() { 0 } else { doc_serial_parse(&x.origin_serial)? };
        Some(DocPatch { doc_id: x.doc_id, rev: x.rev, saved_rev: x.saved_rev, dirty: x.dirty, origin_serial, resnap: x.resnap || x.ops.is_none(), ops: x.ops.unwrap_or_default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_and_resnap() {
        let p = DocPatch::parse(r#"{"v":1,"type":"doc.patch","doc_id":5,"rev":9,"saved_rev":8,"dirty":true,"origin_serial":"18446744073709551615","ops":[{"at":3,"del":1,"ins":"é"}]}"#).unwrap();
        assert_eq!(p.origin_serial, u64::MAX); // past what a JSON number holds exactly
        assert_eq!(p.ops, vec![DocOp { at: 3, del: 1, ins: "é".into() }]);
        assert!(!p.resnap && p.dirty);
        let r = DocPatch::parse(r#"{"type":"doc.patch","doc_id":5,"rev":10,"resnap":true}"#).unwrap();
        assert!(r.resnap && r.ops.is_empty());
        assert!(DocPatch::parse(r#"{"type":"doc.patch","doc_id":0,"ops":[]}"#).is_none());
        assert!(DocPatch::parse(r#"{"type":"toast","doc_id":5}"#).is_none());
        assert!(DocPatch::parse(r#"{"type":"doc.patch","doc_id":5,"origin_serial":"-1","ops":[]}"#).is_none());
        assert!(DocPatch::parse(r#"{"type":"doc.patch","doc_id":5,"origin_serial":"18446744073709551616","ops":[]}"#).is_none());
    }
}
