//! Full-colour marks. An [`Icon`](crate::Icon) uses its SVG as a single-ink mask.

use std::sync::{Arc, LazyLock};

use gpui_kit::{App, Image, ImageFormat, IntoElement, ObjectFit, Pixels, RenderOnce, Window, img, prelude::*, px};

/// The bundled pi artwork, sized like the other harness icons.
pub fn pi_mark(size: gpui_kit::component::Size) -> impl IntoElement {
    use gpui_kit::component::Size;
    let mark = img("icons/pi.svg").flex_none().object_fit(ObjectFit::Contain);
    match size {
        Size::XSmall => mark.size_3(),
        Size::Small => mark.size_3p5(),
        Size::Large => mark.size_6(),
        _ => mark.size_4(),
    }
}

/// The app's icon without its margin, by its width in pixels: every size on a screen of 1x and of 2x, so that
/// none is scaled as it is drawn, which leaves ragged edges (`assets/icon/README.md` says how they are made).
static PICTURES: LazyLock<[(f32, Arc<Image>); 7]> = LazyLock::new(|| {
    let png = |bytes: &[u8]| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()));
    [
        (18., png(include_bytes!("../assets/skipper/18.png"))),
        (24., png(include_bytes!("../assets/skipper/24.png"))),
        (36., png(include_bytes!("../assets/skipper/36.png"))),
        (48., png(include_bytes!("../assets/skipper/48.png"))),
        (64., png(include_bytes!("../assets/skipper/64.png"))),
        (96., png(include_bytes!("../assets/skipper/96.png"))),
        (128., png(include_bytes!("../assets/skipper/128.png"))),
    ]
});

/// The picture of `width` pixels, else the next larger one.
fn picture(width: f32) -> Arc<Image> {
    let (_, image) = PICTURES.iter().find(|(w, _)| *w >= width).unwrap_or(&PICTURES[PICTURES.len() - 1]);
    Arc::clone(image)
}

/// The sizes the mark comes in: 18, 24, 48 and 64 px.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BrandMarkSize {
    #[default]
    Sm,
    /// Beside the wordmark.
    Md,
    /// Over an empty desk.
    Lg,
    /// On Setup.
    Xl,
}

impl BrandMarkSize {
    pub fn edge(self) -> Pixels {
        px(match self {
            Self::Sm => 18.,
            Self::Md => 24.,
            Self::Lg => 48.,
            Self::Xl => 64.,
        })
    }
}

/// The app's icon: Skipper on a navy squircle.
#[derive(IntoElement, Default)]
pub struct BrandMark {
    size: BrandMarkSize,
}

impl BrandMark {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn size(mut self, size: BrandMarkSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for BrandMark {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let edge = self.size.edge();
        img(picture(edge.as_f32() * window.scale_factor())).size(edge).flex_none().object_fit(ObjectFit::Contain)
    }
}
