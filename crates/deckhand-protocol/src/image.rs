//! The images of a Markdown document, for a client that can't read files itself (issue #633).
//!
//! A client names an open document and the image's text as the document has it, never a path. The core
//! looks the text up in the document as it is now, finds the file, and sends it if it is a picture of a
//! kind below and not too large. So this reads nothing the user isn't looking at already, whoever asks. In
//! order: a document the caller can't see is `not_found`, a text that isn't one of its images is
//! `not_in_document`, a file that isn't a picture is `not_an_image`, and a large one is `too_large`.
//!
//! A window or a machine asks with `doc.image`, and the bytes follow on a channel. A browser asks with
//! `GET /api/image?doc=…&source=…`, so that a page can show it with `<img>`; the cookie says who it is.

use crate::{command::files::DocImage, id::DocId, macros::choice};

choice! {
    /// The pictures that are shown. Not SVG: that is a program.
    pub enum ImageKind { Png, Jpeg, Gif, Bmp, Webp }
}

impl ImageKind {
    /// By the file's first bytes. What it is called doesn't count.
    pub fn of(first: &[u8]) -> Option<Self> {
        match first {
            [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(Self::Png),
            [0xff, 0xd8, 0xff, ..] => Some(Self::Jpeg),
            [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(Self::Gif),
            // Its size, a reserved zero, and where its pixels start: "BM" alone begins many a text.
            [b'B', b'M', _, _, _, _, 0, 0, 0, 0, _, _, 0, 0, ..] => Some(Self::Bmp),
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(Self::Webp),
            _ => None,
        }
    }
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Bmp => "image/bmp",
            Self::Webp => "image/webp",
        }
    }
}

/// What a browser asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRoute {
    pub doc: DocId,
    /// As the document writes it: `../shots/a b.png`.
    pub source: String,
}

impl ImageRoute {
    pub const PATH: &'static str = "/api/image";

    /// The request's target.
    pub fn target(&self) -> String {
        let mut source = String::new();
        for byte in self.source.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
                source.push(byte.into());
            } else {
                source.push_str(&format!("%{byte:02X}"));
            }
        }
        // (an id of another machine has an @, which a query may hold)
        format!("{}?doc={}&source={source}", Self::PATH, self.doc)
    }

    /// From the request's target. Exactly these two parameters, in this order, as `target` writes them.
    pub fn read(target: &str) -> Option<Self> {
        let (doc, source) = target.strip_prefix(Self::PATH)?.strip_prefix("?doc=")?.split_once("&source=")?;
        let mut bytes = Vec::with_capacity(source.len());
        let mut rest = source.bytes();
        while let Some(byte) = rest.next() {
            bytes.push(match byte {
                b'%' => {
                    let mut digit = || (rest.next()? as char).to_digit(16);
                    (digit()? * 16 + digit()?) as u8
                }
                b'&' | b'#' | b'+' | b'?' => return None,
                plain => plain,
            });
        }
        let asked = DocImage { doc: doc.parse().ok()?, source: String::from_utf8(bytes).ok()? };
        asked.check().ok()?;
        Some(Self { doc: asked.doc, source: asked.source })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::IMAGE_SOURCE_BYTES_MAX;
    use proptest::prelude::*;

    #[test]
    fn a_picture_is_known_by_its_bytes() {
        let bmp = [&b"BM"[..], &[70, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0]].concat();
        for (bytes, kind) in
            [(&b"\x89PNG\r\n\x1a\n...."[..], ImageKind::Png), (b"\xff\xd8\xff\xe0", ImageKind::Jpeg), (b"GIF89a", ImageKind::Gif), (&bmp, ImageKind::Bmp), (b"RIFF\x10\0\0\0WEBPVP8 ", ImageKind::Webp)]
        {
            assert_eq!(ImageKind::of(bytes), Some(kind));
            assert_eq!(ImageKind::of(&bytes[..bytes.len().min(2)]), None, "too little to tell");
        }
        for other in [&b""[..], b"<svg xmlns=", b"%PDF-1.7", b"BMW is a car maker", b"RIFF\x10\0\0\0WAVE", b"-----BEGIN PRIVATE KEY-----"] {
            assert_eq!(ImageKind::of(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_request_names_a_document_and_never_only_a_file() {
        let route = ImageRoute { doc: DocId::here(7), source: "../shots/a b&c#1.png".into() };
        assert_eq!(route.target(), "/api/image?doc=doc_7&source=../shots/a%20b%26c%231.png");
        for bad in [
            "/api/image",
            "/api/image?source=a.png",
            "/api/image?doc=doc_7",
            "/api/image?doc=doc_7&source=",
            "/api/image?doc=tab_7&source=a",
            "/api/image?doc=doc_7&source=a&source=b",
            "/api/image?doc=doc_7&source=a%2",
            "/api/image?doc=doc_7&source=a%zz",
            "/api/image?doc=doc_7&source=%00",
            "/api/image?doc=doc_7&source=%ff",
            "/api/images?doc=doc_7&source=a",
            "/api/image?source=a&doc=doc_7",
        ] {
            assert_eq!(ImageRoute::read(bad), None, "{bad}");
        }
        let long = |n| ImageRoute { doc: DocId::here(7), source: "a".repeat(n) }.target();
        assert!(ImageRoute::read(&long(IMAGE_SOURCE_BYTES_MAX)).is_some());
        assert!(ImageRoute::read(&long(IMAGE_SOURCE_BYTES_MAX + 1)).is_none());
    }

    proptest! {
        #[test]
        fn a_route_comes_back_as_it_was(doc in 1u64..1_000_000, source in "[^\0]{1,60}") {
            let route = ImageRoute { doc: DocId::here(doc), source };
            prop_assert_eq!(ImageRoute::read(&route.target()), Some(route));
        }
    }
}
