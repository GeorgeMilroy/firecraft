//! The display settings of the data views, and the font they choose (UX-346).

pub use firecraft_ui_core::data_views::settings::*;

use crate::fonts::Type;

/// The font of data values as egui names it.
pub trait DataFace {
    /// The step of the type scale data values are drawn in.
    #[must_use]
    fn data_type(&self) -> Type;

    /// The font data values are drawn in.
    #[must_use]
    fn data_font_id(&self) -> egui::FontId;
}

impl DataFace for DisplaySettings {
    fn data_type(&self) -> Type {
        match (self.data_font, self.data_text_size) {
            (DataFont::Monospace, DataTextSize::Small) => Type::MonoSmall,
            (DataFont::Monospace, DataTextSize::Regular) => Type::Mono,
            (DataFont::Interface, DataTextSize::Small) => Type::Caption,
            (DataFont::Interface, DataTextSize::Regular) => Type::Small,
            (_, DataTextSize::Large) => Type::Body,
        }
    }

    fn data_font_id(&self) -> egui::FontId {
        let size = self.data_type().font().size;
        match self.data_font {
            DataFont::Monospace => egui::FontId::monospace(size),
            DataFont::Interface => egui::FontId::proportional(size),
        }
    }
}
