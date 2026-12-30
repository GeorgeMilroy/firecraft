//! The toolkit's text system, which keeps every line it is given to lay out: what a view draws and
//! does not tell assistive technology is read there.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::mem;
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, Hsla, LineLayout,
    MissingGlyphSink, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size,
    TextRenderingMode,
};
use gpui_renderer_wgpu::CosmicTextSystem;

pub(super) struct Lines {
    system: CosmicTextSystem,
    drawn: Mutex<BTreeSet<String>>,
}

impl Lines {
    pub(super) fn of(system: CosmicTextSystem) -> Self {
        Self {
            system,
            drawn: Mutex::default(),
        }
    }

    /// The lines laid out since the last call. The toolkit does not lay out again what stood in
    /// the frame before.
    pub(super) fn take(&self) -> BTreeSet<String> {
        mem::take(&mut *self.drawn.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl PlatformTextSystem for Lines {
    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let mut drawn = self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        if !drawn.contains(text) {
            drawn.insert(text.to_owned());
        }
        drop(drawn);
        self.system.layout_line(text, font_size, runs)
    }

    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        self.system.add_fonts(fonts)
    }

    fn set_missing_glyph_sink(&self, sink: Option<Arc<dyn MissingGlyphSink>>) {
        self.system.set_missing_glyph_sink(sink);
    }

    fn all_font_names(&self) -> Vec<String> {
        self.system.all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        self.system.font_id(descriptor)
    }

    fn prewarm_fonts(&self, font_ids: &[FontId]) {
        self.system.prewarm_fonts(font_ids);
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.system.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        self.system.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        self.system.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.system.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.system.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        self.system.rasterize_glyph(params, raster_bounds)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.system.recommended_rendering_mode(font_id, font_size)
    }

    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.system.glyph_dilation_for_color(color)
    }
}

#[cfg(test)]
mod tests {
    use firecraft_gui::text::SANS;
    use gpui::{
        Context, IntoElement, ParentElement as _, Render, Styled as _, Window, deferred, div, px,
    };

    use crate::gui::Setup;

    /// Texts that assistive technology is told nothing of.
    struct Drawn(&'static str);

    impl Render for Drawn {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let cut = div().w(px(60.0)).truncate().child("cut short in its box");
            div()
                .size_full()
                .font_family(SANS)
                .child(self.0)
                .child(cut)
                .child(deferred(div().absolute().child("over the rest")))
        }
    }

    #[test]
    fn what_is_only_drawn_is_read_once_whole_cut_short_or_over_the_rest() {
        covers!("ARC-070");
        let mut stage = Setup::new(400.0, 200.0).mount(|_, _| Drawn("as it stands"));
        assert!(stage.tree().nodes.is_empty());
        let drawn = stage.drawn_text();
        assert!(drawn.contains("as it stands"), "{drawn:?}");
        assert!(drawn.contains("over the rest"), "{drawn:?}");
        let is_cut = |line: &String| line.starts_with("cut") && line.ends_with('…');
        assert!(drawn.iter().any(is_cut), "{drawn:?}");
        // What still stands is not read again, and what comes is.
        assert!(!stage.drawn_text().contains("as it stands"));
        stage.change(|view, _, _| view.0 = "something else");
        assert!(stage.drawn_text().contains("something else"));
    }
}
