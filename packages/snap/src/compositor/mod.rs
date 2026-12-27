use std::borrow::Cow;
use std::sync::Arc;

use rayon::prelude::*;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, PixmapMut, Stroke, StrokeDash,
    Transform,
};

use crate::config::RuntimeSessionConfig;
use crate::coords::{CanvasLocalPt, PhysicalPx, PhysicalRect};
use crate::i18n::{Locale, ShortcutHudStrings, UiStrings, V3UiStrings, V4UiStrings, V6UiStrings};
use crate::pal::MonitorSnapshot;
use crate::plugin::aspect::AspectRatioPreset;
use crate::plugin::backdrop::BackdropStyle;
use crate::plugin::emoji::{
    EMOJI_GROUPS, EMOJI_PICKER_COLS, EMOJI_PICKER_VISIBLE_ROWS, filter_unicode_emojis,
};
use crate::plugin::highlight::{MAX_HIGHLIGHT_CORNER_RADIUS_PT, MIN_HIGHLIGHT_CORNER_RADIUS_PT};
use crate::plugin::mosaic::MosaicMode;
use crate::plugin::{
    ARROW_PALETTE, ARROW_WIDTHS, AnnotateShapeKind, ArrowStyle, COUNTER_SIZES, DrawPrimitive,
    EMOJI_SIZES, HIGHLIGHT_DIM_PRESETS, HIGHLIGHT_OUTLINE_PALETTE, HIGHLIGHT_OUTLINE_WIDTHS,
    LOUPE_BORDER_WIDTHS, LOUPE_ZOOMS, LoupeDragMode, MARKER_WIDTHS, MOSAIC_BLOCK_SIZES,
    MarkerStyle, StickerKind, TEXT_FONT_SIZES, TextStyle,
};
use crate::render::emoji::render_emoji_sticker;
#[cfg(target_os = "macos")]
use crate::render::metal::{MmapU8Buffer, MmapU32Buffer};
use crate::render::parallel::{
    HighlightBox, LIVE_DIM_PIXEL, apply_spotlight_highlights_argb_parallel,
    apply_spotlight_highlights_rgba_parallel, blend_pixel_premul_alpha,
    blit_dimmed_with_reveal_parallel, blit_dimmed_with_reveal_subrect,
    blit_live_mask_with_reveal_parallel, blit_live_mask_with_reveal_subrect, dim_pixel_argb,
    div255, pack_rgb, rgba_to_argb_into_parallel,
};
use crate::render::sketch::{
    draw_callout_sticker, draw_marker_stroke, draw_sketch_arrow, draw_sketch_shape,
    draw_step_counter, draw_text_sticker, text_badge_corner_radius,
};
use crate::scene::{AnnotationItem, CanvasBounds, SelectionShape, ShapeMask, build_shape_path};
use crate::text::TextEngine;
use crate::theme::PlatformTheme;

mod buffer;
mod effects;
mod export;
mod frame;
mod hud;
mod icons;
mod layout;
mod primitives;
#[cfg(test)]
mod tests;
mod toolbar_draw;

#[cfg(target_os = "macos")]
pub use buffer::PixelU32Buffer;
pub use buffer::{MonitorCanvasCache, OverlayScratch};
pub use export::{composite_crop_rgba, export_selection_rgba, export_selection_rgba_from_cache};
pub use frame::{
    HandleKind, OverlayRenderState, SnapDetectMode, render_overlay_frame, selection_handles,
};
pub use hud::MAG_PRESETS;
pub use layout::{
    ActiveTool, AspectBarParams, ElementVariantBarLayout, ElementVariantHit, EmojiPickerLayout,
    EmojiPickerLayoutParams, EnabledToolbarTools, ToolbarButton, ToolbarHit, ToolbarLayout,
    compute_element_variant_bar, compute_hover_settings_rect,
};

use buffer::*;
use effects::*;
use export::*;
use hud::*;
use icons::*;
use primitives::*;
use toolbar_draw::*;
