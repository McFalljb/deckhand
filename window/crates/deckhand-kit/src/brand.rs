//! Skipper, Deckhand's mark, in its own colours: what an [`Icon`](crate::Icon), drawn in one ink, cannot be.

use std::sync::{Arc, LazyLock};

use gpui_kit::{App, Image, ImageFormat, IntoElement, ObjectFit, Pixels, RenderOnce, Window, img, prelude::*, px};

use crate::theme::KitThemeExt as _;

/// The badge, drawn for small sizes. GPUI rasterises it at 64 px.
static BADGE: LazyLock<Arc<Image>> = LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Svg, include_bytes!("../../../../assets/icon/Mark.svg").to_vec())));

/// The app's icon: `assets/icon/Deckhand.png` at 128 px, twice the largest size.
static TILE: LazyLock<Arc<Image>> = LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../assets/skipper.png").to_vec())));

/// The sizes the mark comes in: 18, 24, 48 and 64 px.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BrandMarkSize {
    /// Beside the wordmark.
    #[default]
    Sm,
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

/// Skipper on a navy squircle: the badge up to `Md`, the app's icon from `Lg`.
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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let image = match self.size {
            BrandMarkSize::Sm | BrandMarkSize::Md => &BADGE,
            BrandMarkSize::Lg | BrandMarkSize::Xl => &TILE,
        };
        img(Arc::clone(image)).size(self.size.edge()).flex_none().object_fit(ObjectFit::Contain).rounded(cx.kit().radius_sm())
    }
}
