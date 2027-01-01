//! Text measurement and drawing with DirectWrite.

use crate::color::Color;
use crate::surface::Surface;
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::core::{Result, w};
use windows_numerics::Vector2;

/// Horizontal alignment inside a rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// A font style. Sizes are in DIPs; callers scale by DPI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub semibold: bool,
    pub align: Align,
}

impl TextStyle {
    pub const fn new(size: f32, semibold: bool, align: Align) -> Self {
        Self {
            size,
            semibold,
            align,
        }
    }
}

/// Keep enough layouts for one five-metric strip and a few changing
/// values. The cache belongs to the strip's text engine, never the DIB.
const MAX_STRIP_LAYOUTS: usize = 16;

struct StripLayout {
    text: String,
    style: TextStyle,
    size: (f32, f32),
    layout: IDWriteTextLayout,
}

type StyleKey = (u32, bool, Align);

/// Owns the DirectWrite factory and its caches.
///
/// `CreateTextFormat` allocates a COM object, and the strip redraws the same
/// handful of strings every tick, so both the formats and the measured widths
/// are kept. Widths are the expensive part: measuring goes through a text
/// layout, and the strip asks for the same dozen strings at 1 Hz.
pub struct TextEngine {
    factory: IDWriteFactory,
    formats: HashMap<StyleKey, IDWriteTextFormat>,
    widths: HashMap<StyleKey, HashMap<String, f32>>,
    strip_layouts: Vec<StripLayout>,
}

impl TextEngine {
    pub fn new() -> Result<Self> {
        // SAFETY: shared factory, no pointers passed.
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        Ok(Self {
            factory,
            formats: HashMap::new(),
            widths: HashMap::new(),
            strip_layouts: Vec::new(),
        })
    }

    fn format(&mut self, style: TextStyle) -> Result<IDWriteTextFormat> {
        let key = (
            (style.size * 10.0).round() as u32,
            style.semibold,
            style.align,
        );
        if let Some(format) = self.formats.get(&key) {
            return Ok(format.clone());
        }

        let weight: DWRITE_FONT_WEIGHT = if style.semibold {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };

        // SAFETY: the family name is a static wide string; the factory returns
        // a reference-counted format object.
        let format = unsafe {
            self.factory.CreateTextFormat(
                w!("Segoe UI Variable Text"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                style.size,
                w!("en-us"),
            )?
        };

        let alignment: DWRITE_TEXT_ALIGNMENT = match style.align {
            Align::Left => windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_TRAILING,
        };

        // SAFETY: setters only mutate the format we own.
        unsafe {
            let _ = format.SetTextAlignment(alignment);
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            // Keep long Windows descriptions inside the name column. The
            // format owns the ellipsis, so this costs nothing on subsequent draws.
            if let Ok(sign) = self.factory.CreateEllipsisTrimmingSign(&format) {
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                let _ = format.SetTrimming(&trimming, &sign);
            }
        }

        self.formats.insert(key, format.clone());
        Ok(format)
    }

    fn layout(&mut self, text: &str, style: TextStyle) -> Result<IDWriteTextLayout> {
        let format = self.format(style)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the slice and format outlive the call; generous max size.
        unsafe {
            self.factory
                .CreateTextLayout(&wide, &format, 4096.0, 4096.0)
        }
    }

    /// Measured width of `text` in DIPs.
    pub fn measure(&mut self, text: &str, style: TextStyle) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let key = (
            (style.size * 10.0).round() as u32,
            style.semibold,
            style.align,
        );
        if let Some(width) = self.widths.get(&key).and_then(|group| group.get(text)) {
            return *width;
        }

        let width = match self.layout(text, style) {
            Ok(layout) => {
                let mut metrics = DWRITE_TEXT_METRICS::default();
                // SAFETY: `metrics` is a valid out-parameter.
                if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
                    metrics.widthIncludingTrailingWhitespace
                } else {
                    0.0
                }
            }
            Err(_) => 0.0,
        };
        self.widths
            .entry(key)
            .or_default()
            .insert(text.into(), width);
        width
    }

    /// Reuse DirectWrite's shaping and line layout between strip updates.
    /// Only the origin and brush change on movement, hover or theme changes.
    /// Other surfaces keep their transient text (such as file names) uncached.
    pub fn draw_strip(
        &mut self,
        surface: &mut Surface,
        text: &str,
        rect: (f32, f32, f32, f32),
        style: TextStyle,
        color: Color,
    ) -> Result<()> {
        let (x, y, width, height) = rect;
        if text.is_empty() || width <= 0.0 || height <= 0.0 {
            return Ok(());
        }
        let size = (width, height);
        if let Some(index) = self
            .strip_layouts
            .iter()
            .position(|item| item.style == style && item.size == size && item.text == text)
        {
            // Keep the hot labels and stable readings at the end.
            self.strip_layouts[index..].rotate_left(1);
        } else {
            let format = self.format(style)?;
            let wide: Vec<u16> = text.encode_utf16().collect();
            // SAFETY: DirectWrite copies the text during creation. The UTF-16
            // slice and the reference-counted format are live throughout.
            let layout = unsafe {
                self.factory
                    .CreateTextLayout(&wide, &format, width, height)?
            };
            if self.strip_layouts.len() == MAX_STRIP_LAYOUTS {
                self.strip_layouts.remove(0);
            }
            self.strip_layouts.push(StripLayout {
                text: text.into(),
                style,
                size,
                layout,
            });
        }
        if let Some(item) = self.strip_layouts.last() {
            let (_, brush) = surface.brush_for(color);
            // SAFETY: the surface owns the target and brush, and the chosen
            // immutable layout is retained throughout this call.
            unsafe {
                surface.render_target().DrawTextLayout(
                    Vector2::new(x, y),
                    &item.layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
        Ok(())
    }

    /// Draw `text` inside `rect` (physical pixels).
    pub fn draw(
        &mut self,
        surface: &mut Surface,
        text: &str,
        rect: (f32, f32, f32, f32),
        style: TextStyle,
        color: Color,
    ) -> Result<()> {
        if text.is_empty() || rect.2 <= 0.0 || rect.3 <= 0.0 {
            return Ok(());
        }
        let format = self.format(style)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let (x, y, width, height) = rect;
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        };
        let (_, brush) = surface.brush_for(color);

        // SAFETY: all descriptors are valid; the brush and format outlive the call.
        unsafe {
            surface.render_target().DrawText(
                &wide,
                &format,
                &rect,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_layout_reuse_preserves_text_pixels_across_scale_hover_and_motion() {
        let mut renderer = crate::Renderer::new().expect("renderer");
        let mut surface = renderer.surface(200, 65).expect("strip");
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for (label, size, align) in [
                ("CPU", 8.5, Align::Center),
                ("100%", 11.0, Align::Center),
                ("↓ 99.9 MiB/s", 9.5, Align::Left),
            ] {
                let style = TextStyle::new(size * scale, true, align);
                for (x, width, ink) in [
                    (0.0, 64.0, Color::rgb(245, 245, 245)),
                    (12.0, 64.0, Color::rgba(51, 120, 174, 120)),
                    (4.0, 30.0, Color::rgb(24, 24, 24)),
                ] {
                    let rect = (x * scale, 4.5 * scale, width * scale, 17.0 * scale);
                    let bg = Color::rgba(0, 0, 0, 1);
                    surface.begin(bg);
                    renderer
                        .text
                        .draw(&mut surface, label, rect, style, ink)
                        .unwrap();
                    surface.end();
                    let expected = surface.pixels_rgba();
                    surface.begin(bg);
                    renderer
                        .text
                        .draw_strip(&mut surface, label, rect, style, ink)
                        .unwrap();
                    surface.end();
                    assert!(
                        surface.pixels_rgba() == expected,
                        "{label}, {scale}, {rect:?}"
                    );
                }
            }
        }
        assert_eq!(renderer.text.strip_layouts.len(), MAX_STRIP_LAYOUTS);
    }
}
