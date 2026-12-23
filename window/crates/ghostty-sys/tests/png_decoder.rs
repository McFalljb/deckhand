//! The PNG decoder is the process's, and set before its first terminal: a process of its own.

use ghostty_sys::{DecodedPng, Error, PixelFormat, Terminal, set_png_decoder};

#[test]
fn a_decoder_is_set_once_before_any_terminal() {
    set_png_decoder(|b| (b == b"two pixels").then(|| DecodedPng { width: 2, height: 1, rgba: vec![9; 8] })).unwrap();
    assert_eq!(set_png_decoder(|_| None), Err(Error::InvalidValue), "the first stays");
    let mut t = Terminal::new(20, 6).unwrap();
    assert_eq!(set_png_decoder(|_| None), Err(Error::InvalidValue));
    t.set_kitty_image_limit(1 << 20);
    t.resize(20, 6, 10, 20).unwrap();
    t.write(b"\x1b_Ga=T,f=100,i=8,q=2;dHdvIHBpeGVscw==\x1b\\"); // "two pixels"
    let png = t.kitty_image(8).unwrap();
    assert_eq!((png.width, png.height, png.format, png.pixels), (2, 1, PixelFormat::Rgba, &[9; 8][..]));
}
