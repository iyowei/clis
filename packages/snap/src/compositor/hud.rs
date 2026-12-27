use super::*;

pub(super) enum HudKeyToken {
    Key(&'static str),
    Slash,
}

pub(super) type HudRowTag = Option<(&'static str, bool, bool)>;

pub(super) struct ShortcutHudLayout {
    pub(super) rect: PhysicalRect,
    pub(super) key_col_w_px: f32,
    pub(super) row_h_px: f32,
    pub(super) rows: Vec<(Vec<HudKeyToken>, &'static str, HudRowTag)>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_shortcut_hud_layout(
    state: &OverlayRenderState<'_>,
    mon_w: u32,
    mon_h: u32,
    s: f32,
    hud: ShortcutHudStrings,
    magnifier_rect: Option<PhysicalRect>,
    badge_rect: Option<PhysicalRect>,
    settings_rect: Option<PhysicalRect>,
) -> Option<ShortcutHudLayout> {
    if mon_w < (460.0 * s) as u32 || mon_h < (260.0 * s) as u32 {
        return None;
    }

    let primary_mod = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };

    let mode_tag = if state.snap_detect_mode == SnapDetectMode::Element {
        let label = if state.ax_trusted {
            hud.mode_element
        } else {
            hud.mode_element_need_ax
        };
        Some((label, true, !state.ax_trusted))
    } else {
        Some((hud.mode_window, false, false))
    };

    let cursor_tag = if state.captured_cursor_px.is_some() {
        Some((hud.cursor_on_tag, true, false))
    } else {
        None
    };

    let mut rows = vec![
        (
            vec![
                HudKeyToken::Key("W"),
                HudKeyToken::Key("A"),
                HudKeyToken::Key("S"),
                HudKeyToken::Key("D"),
            ],
            hud.nudge_1px,
            None,
        ),
        (vec![HudKeyToken::Key("Tab")], hud.toggle_detect, mode_tag),
        (
            vec![HudKeyToken::Key(primary_mod), HudKeyToken::Key("A")],
            hud.select_fullscreen,
            None,
        ),
        (
            vec![
                HudKeyToken::Key("R"),
                HudKeyToken::Key("⇧"),
                HudKeyToken::Key("R"),
            ],
            hud.repeat_last,
            None,
        ),
        (
            vec![HudKeyToken::Key(","), HudKeyToken::Key(".")],
            hud.history_nav,
            None,
        ),
        (
            vec![
                HudKeyToken::Key("`"),
                HudKeyToken::Slash,
                HudKeyToken::Key("!"),
            ],
            hud.toggle_cursor,
            cursor_tag,
        ),
    ];
    if state.is_live_preview {
        rows.insert(0, (vec![HudKeyToken::Key("F")], hud.freeze_live, None));
    }

    let keycap_w = |label: &str| -> f32 {
        if label.chars().count() <= 1 {
            21.0 * s
        } else {
            let (tw, _) = TextEngine::global().measure(label, 10.5 * s, false);
            (tw + 12.0 * s).max(32.0 * s)
        }
    };
    let gap_k = 4.5 * s;
    let slash_w = 10.0 * s;

    let mut max_keys_w = 0.0_f32;
    let mut max_right_w = 0.0_f32;
    for (tokens, desc, tag) in &rows {
        let mut kw = 0.0_f32;
        for (i, tok) in tokens.iter().enumerate() {
            if i > 0 {
                kw += gap_k;
            }
            kw += match tok {
                HudKeyToken::Key(k) => keycap_w(k),
                HudKeyToken::Slash => slash_w,
            };
        }
        max_keys_w = max_keys_w.max(kw);

        let (dw, _) = TextEngine::global().measure(desc, 12.0 * s, false);
        let tag_w = if let Some((t, _, _)) = tag {
            let (tw, _) = TextEngine::global().measure(t, 10.0 * s, false);
            tw + 20.0 * s
        } else {
            0.0
        };
        max_right_w = max_right_w.max(dw + tag_w);
    }

    let pad_x = 14.0 * s;
    let pad_y = 12.0 * s;
    let col_gap = 12.0 * s;
    let row_h_px = 26.0 * s;
    let total_w = (pad_x * 2.0 + max_keys_w + col_gap + max_right_w).ceil() as u32;
    let total_h = (pad_y * 2.0 + (rows.len() as f32) * row_h_px).ceil() as u32;

    let margin = (20.0 * s).round() as i32;
    let mw_i = i32::try_from(mon_w).unwrap_or(0);
    let mh_i = i32::try_from(mon_h).unwrap_or(0);
    let w_i = i32::try_from(total_w).unwrap_or(0);
    let h_i = i32::try_from(total_h).unwrap_or(0);
    let left_x = margin;
    let right_x = (mw_i - w_i - margin).max(margin);
    let bottom_y = (mh_i - h_i - margin).max(margin);
    let br_y = match settings_rect {
        Some(sr) => (sr.y - h_i - (10.0 * s).round() as i32).max(margin),
        None => bottom_y,
    };
    let safe_top_px = (state.safe_area_top_pt.max(0.0) * s).ceil() as i32;
    let top_y = (margin + safe_top_px).min(bottom_y);

    let candidates = [
        PhysicalRect {
            x: left_x,
            y: bottom_y,
            w: total_w,
            h: total_h,
        },
        PhysicalRect {
            x: left_x,
            y: top_y,
            w: total_w,
            h: total_h,
        },
        PhysicalRect {
            x: right_x,
            y: br_y,
            w: total_w,
            h: total_h,
        },
        PhysicalRect {
            x: right_x,
            y: top_y,
            w: total_w,
            h: total_h,
        },
    ];

    let overlaps_padded = |a: PhysicalRect, b: PhysicalRect, pad: i32| -> bool {
        let ax2 = a.x + i32::try_from(a.w).unwrap_or(0);
        let ay2 = a.y + i32::try_from(a.h).unwrap_or(0);
        let bx2 = b.x + i32::try_from(b.w).unwrap_or(0);
        let by2 = b.y + i32::try_from(b.h).unwrap_or(0);
        a.x < bx2 + pad && ax2 + pad > b.x && a.y < by2 + pad && ay2 + pad > b.y
    };

    let mag_pad = (14.0 * s).round() as i32;
    let cur_pad = (24.0 * s).round() as i32;
    let badge_pad = (8.0 * s).round() as i32;

    let best_rect = candidates
        .into_iter()
        .min_by_key(|cand| {
            let mut penalty = 0_u32;
            if magnifier_rect.is_some_and(|mr| overlaps_padded(*cand, mr, mag_pad)) {
                penalty += 10_000;
            }
            if let Some(c) = state.cursor_px
                && c.x >= cand.x - cur_pad
                && c.x <= cand.x + w_i + cur_pad
                && c.y >= cand.y - cur_pad
                && c.y <= cand.y + h_i + cur_pad
            {
                penalty += 10_000;
            }
            if badge_rect.is_some_and(|br| overlaps_padded(*cand, br, badge_pad)) {
                penalty += 5_000;
            }
            if state
                .snapped_window
                .is_some_and(|wr| overlaps_padded(*cand, wr, 4))
            {
                penalty += 100;
            }
            penalty
        })
        .unwrap_or(candidates[0]);

    Some(ShortcutHudLayout {
        rect: best_rect,
        key_col_w_px: max_keys_w,
        row_h_px,
        rows,
    })
}

pub(super) fn draw_shortcut_hud_card(
    pm: &mut PixmapMut<'_>,
    local_r: PhysicalRect,
    layout: &ShortcutHudLayout,
    s: f32,
    theme: &PlatformTheme,
) {
    draw_panel_chrome(pm, local_r, 10.0 * s, theme, true);

    let pad_x = 14.0 * s;
    let pad_y = 12.0 * s;
    let col_gap = 12.0 * s;
    let gap_k = 4.5 * s;
    let slash_w = 10.0 * s;
    let cap_h = 20.0 * s;
    let cap_r = 5.0 * s;

    let keycap_w = |label: &str| -> f32 {
        if label.chars().count() <= 1 {
            21.0 * s
        } else {
            let (tw, _) = TextEngine::global().measure(label, 10.5 * s, false);
            (tw + 12.0 * s).max(32.0 * s)
        }
    };

    let keys_right_x = local_r.x as f32 + pad_x + layout.key_col_w_px;
    let desc_x = keys_right_x + col_gap;

    for (row_idx, (tokens, desc, tag)) in layout.rows.iter().enumerate() {
        let row_y = local_r.y as f32 + pad_y + (row_idx as f32) * layout.row_h_px;
        let cap_y = row_y + (layout.row_h_px - cap_h) * 0.5;

        let mut row_kw = 0.0_f32;
        for (i, tok) in tokens.iter().enumerate() {
            if i > 0 {
                row_kw += gap_k;
            }
            row_kw += match tok {
                HudKeyToken::Key(k) => keycap_w(k),
                HudKeyToken::Slash => slash_w,
            };
        }
        let mut kx = keys_right_x - row_kw;
        for (i, tok) in tokens.iter().enumerate() {
            if i > 0 {
                kx += gap_k;
            }
            match tok {
                HudKeyToken::Key(k) => {
                    let kw = keycap_w(k);
                    let kr = PhysicalRect {
                        x: kx.round() as i32,
                        y: cap_y.round() as i32,
                        w: kw.round().max(1.0) as u32,
                        h: cap_h.round().max(1.0) as u32,
                    };
                    fill_rounded_rect(pm, kr, cap_r, [255, 255, 255, 20]);
                    stroke_rounded_rect(
                        pm,
                        kx,
                        cap_y,
                        kw,
                        cap_h,
                        cap_r,
                        [255, 255, 255, 198],
                        1.15 * s,
                    );
                    draw_centered_text(pm, kr, k, 10.5 * s, [250, 250, 254, 255], true);
                    kx += kw;
                }
                HudKeyToken::Slash => {
                    let sr = PhysicalRect {
                        x: kx.round() as i32,
                        y: cap_y.round() as i32,
                        w: slash_w.round().max(1.0) as u32,
                        h: cap_h.round().max(1.0) as u32,
                    };
                    draw_centered_text(pm, sr, "/", 11.5 * s, [215, 215, 224, 210], false);
                    kx += slash_w;
                }
            }
        }

        let (_, th) = TextEngine::global().measure(desc, 12.0 * s, false);
        let text_y = row_y + (layout.row_h_px - th) * 0.5;
        TextEngine::global().draw(
            pm,
            desc,
            desc_x,
            text_y,
            12.0 * s,
            [246, 246, 250, 255],
            false,
        );

        if let Some((tag_txt, active, warn)) = tag {
            let (dw, _) = TextEngine::global().measure(desc, 12.0 * s, false);
            let (tw, _) = TextEngine::global().measure(tag_txt, 10.0 * s, false);
            let pw = tw + 12.0 * s;
            let ph = 18.0 * s;
            let px = desc_x + dw + 8.0 * s;
            let py = row_y + (layout.row_h_px - ph) * 0.5;
            let pr = PhysicalRect {
                x: px.round() as i32,
                y: py.round() as i32,
                w: pw.round().max(1.0) as u32,
                h: ph.round().max(1.0) as u32,
            };
            let bg = if *warn {
                [255, 159, 10, 86]
            } else if *active {
                [10, 132, 255, 118]
            } else {
                [255, 255, 255, 24]
            };
            fill_rounded_rect(pm, pr, 4.5 * s, bg);
            draw_centered_text(pm, pr, tag_txt, 10.0 * s, [248, 248, 252, 255], false);
        }
    }
}

pub(super) fn truncate_name(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in s.chars().enumerate() {
        if idx + 1 >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// 放大镜视野/倍率预设: `(每原像素显示逻辑 pt, 采样半径, 视野角标)`.
pub const MAG_PRESETS: [(f64, i32, &str); 3] = [
    (2.5, 26, "53px · ↕"),
    (4.0, 16, "33px · ↕"),
    (6.0, 11, "23px · ↕"),
];

pub(super) struct MagnifierCard {
    pub(super) card_rect: PhysicalRect,
    pub(super) grid_rect: PhysicalRect,
    pub(super) zoom: i32,
    pub(super) grid_radius: i32,
    pub(super) fov_label: &'static str,
}

pub(super) fn compute_magnifier_card(
    mon_w: u32,
    mon_h: u32,
    cursor: PhysicalPx,
    scale: f64,
    zoom_idx: usize,
) -> Option<MagnifierCard> {
    let s = scale.clamp(1.0, 3.0);
    let (zoom_pt, grid_radius, fov_label) =
        MAG_PRESETS.get(zoom_idx).copied().unwrap_or(MAG_PRESETS[1]);
    let zoom = (zoom_pt * s).round().max(3.0) as i32;
    let grid_size = (grid_radius * 2 + 1) * zoom;
    let pad = (6.0 * s).round() as i32;
    let footer_h = (34.0 * s).round() as i32;
    let card_w = grid_size + pad * 2;
    let card_h = grid_size + pad * 2 + footer_h;
    let grid_x = pad;
    let offset = (20.0 * s).round() as i32;
    let margin = (10.0 * s).round() as i32;

    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    if mw < card_w + margin * 2 || mh < card_h + margin * 2 {
        return None;
    }

    let bx = if cursor.x + offset + card_w + margin <= mw {
        cursor.x + offset
    } else {
        cursor.x - offset - card_w
    }
    .clamp(margin, mw - card_w - margin);

    let by = if cursor.y + offset + card_h + margin <= mh {
        cursor.y + offset
    } else {
        cursor.y - offset - card_h
    }
    .clamp(margin, mh - card_h - margin);

    Some(MagnifierCard {
        card_rect: PhysicalRect {
            x: bx,
            y: by,
            w: u32::try_from(card_w).unwrap_or(1),
            h: u32::try_from(card_h).unwrap_or(1),
        },
        grid_rect: PhysicalRect {
            x: bx + grid_x,
            y: by + pad,
            w: u32::try_from(grid_size).unwrap_or(1),
            h: u32::try_from(grid_size).unwrap_or(1),
        },
        zoom,
        grid_radius,
        fov_label,
    })
}

pub(super) fn draw_magnifier_pixels(
    buf: &mut [u32],
    orig_argb: &[u32],
    mon_w: u32,
    mon_h: u32,
    cursor: PhysicalPx,
    mag: &MagnifierCard,
) {
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let zoom = mag.zoom;
    let gr = mag.grid_radius;
    let gx0 = mag.grid_rect.x;
    let gy0 = mag.grid_rect.y;

    for gy in -gr..=gr {
        for gx in -gr..=gr {
            let sx = cursor.x + gx;
            let sy = cursor.y + gy;
            let sample = if sx >= 0 && sx < mw && sy >= 0 && sy < mh {
                orig_argb[(sy as usize) * (mon_w as usize) + (sx as usize)]
            } else {
                0x0016_161a
            };
            let px0 = gx0 + (gx + gr) * zoom;
            let py0 = gy0 + (gy + gr) * zoom;
            for dy in 0..zoom {
                let row = ((py0 + dy) as usize) * (mon_w as usize);
                for dx in 0..zoom {
                    let is_grid = dx == 0 || dy == 0;
                    let is_center = gx == 0
                        && gy == 0
                        && (dx == 0 || dy == 0 || dx == zoom - 1 || dy == zoom - 1);
                    // 全视窗贯通十字准星导轨: 让中心行/列在整张放大镜内直接拉出水平与垂直对齐线
                    let is_sight_rail = (gy == 0 && (dy == 0 || dy == zoom - 1))
                        || (gx == 0 && (dx == 0 || dx == zoom - 1));
                    let px = if is_center {
                        0xff38_bdf8
                    } else if is_sight_rail {
                        let r = ((((sample >> 16) & 0xff) * 140) + 56 * 116) >> 8;
                        let g = ((((sample >> 8) & 0xff) * 140) + 189 * 116) >> 8;
                        let b = (((sample & 0xff) * 140) + 248 * 116) >> 8;
                        0xFF00_0000 | (r << 16) | (g << 8) | b
                    } else if is_grid && zoom >= 5 {
                        let r = (((sample >> 16) & 0xff) * 218) >> 8;
                        let g = (((sample >> 8) & 0xff) * 218) >> 8;
                        let b = ((sample & 0xff) * 218) >> 8;
                        0xFF00_0000 | (r << 16) | (g << 8) | b
                    } else {
                        sample | 0xFF00_0000
                    };
                    let idx = row + (px0 + dx) as usize;
                    if idx < buf.len() {
                        buf[idx] = px;
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_magnifier_overlay(
    pm: &mut PixmapMut<'_>,
    cursor: PhysicalPx,
    sample_rgb: [u8; 3],
    local_card_rect: PhysicalRect,
    local_grid_rect: PhysicalRect,
    fov_label: &str,
    scale: f32,
    theme: &PlatformTheme,
) {
    draw_panel_chrome(
        pm,
        local_card_rect,
        theme.magnifier_radius_pt * scale,
        theme,
        true,
    );
    stroke_rounded_rect(
        pm,
        local_grid_rect.x as f32 + 0.5,
        local_grid_rect.y as f32 + 0.5,
        (local_grid_rect.w as f32 - 1.0).max(1.0),
        (local_grid_rect.h as f32 - 1.0).max(1.0),
        3.0 * scale,
        [255, 255, 255, 72],
        1.0,
    );

    let [sr, sg, sb] = sample_rgb;
    let footer_y =
        (local_grid_rect.y + i32::try_from(local_grid_rect.h).unwrap_or(0)) as f32 + 6.0 * scale;
    let text_left = local_grid_rect.x as f32 + 1.0 * scale;
    let swatch_r = 4.0 * scale;
    let swatch_cx = text_left + swatch_r;
    let swatch_cy = footer_y + 5.5 * scale;
    draw_circle(pm, swatch_cx, swatch_cy, swatch_r, [sr, sg, sb, 255]);
    draw_circle_stroke(
        pm,
        swatch_cx,
        swatch_cy,
        swatch_r,
        [255, 255, 255, 160],
        1.0,
    );

    let hex = format!("#{sr:02X}{sg:02X}{sb:02X}");
    TextEngine::global().draw(
        pm,
        &hex,
        swatch_cx + swatch_r + 5.0 * scale,
        footer_y,
        10.5 * scale,
        [245, 245, 247, 255],
        true,
    );

    let (fw, _) = TextEngine::global().measure(fov_label, 9.0 * scale, true);
    let fov_x = (local_grid_rect.x + i32::try_from(local_grid_rect.w).unwrap_or(0)) as f32
        - 2.0 * scale
        - fw;
    TextEngine::global().draw(
        pm,
        fov_label,
        fov_x.max(swatch_cx + swatch_r + 48.0 * scale),
        footer_y + 1.0 * scale,
        9.0 * scale,
        [120, 210, 255, 210],
        true,
    );

    let pos_txt = format!("{},{} · C HEX", cursor.x, cursor.y);
    TextEngine::global().draw(
        pm,
        &pos_txt,
        text_left,
        footer_y + 15.5 * scale,
        9.0 * scale,
        [176, 178, 188, 255],
        true,
    );
}

pub(super) fn compute_tooltip_layout(
    state: &OverlayRenderState<'_>,
    mon_w: u32,
    mon_h: u32,
    s: f32,
) -> Option<(PhysicalRect, Cow<'static, str>)> {
    let hovered = state.hovered_toolbar?;
    let hit_box = state
        .toolbar
        .boxes
        .iter()
        .chain(
            state
                .toolbar
                .emoji_picker
                .iter()
                .flat_map(|ep| ep.boxes.iter()),
        )
        .chain(
            state
                .toolbar
                .variant_bar
                .iter()
                .flat_map(|vb| vb.items.iter().map(|(b, _)| b)),
        )
        .find(|b| b.hit == hovered)?;
    let ui = UiStrings::for_locale(state.locale);
    let v3 = V3UiStrings::for_locale(state.locale);
    let v4 = V4UiStrings::for_locale(state.locale);
    let v6 = V6UiStrings::for_locale(state.locale);
    let label: Cow<'static, str> = match hovered {
        ToolbarHit::Button(ToolbarButton::Select) => {
            Cow::Owned(format!("{} · {}", v3.select, v3.select_tip))
        }
        ToolbarHit::Button(ToolbarButton::Shape) => Cow::Owned(format!("{}  G", v3.shape)),
        ToolbarHit::Button(ToolbarButton::PixelSnap) => Cow::Borrowed(v6.pixel_snap_tip),
        ToolbarHit::Button(ToolbarButton::Arrow) => Cow::Borrowed(v4.arrow_tip),
        ToolbarHit::Button(ToolbarButton::ShapeAnnotate) => Cow::Borrowed(v4.shape_box_tip),
        ToolbarHit::Button(ToolbarButton::Marker) => Cow::Borrowed(v6.marker_tip),
        ToolbarHit::Button(ToolbarButton::Counter) => Cow::Borrowed(v6.counter_tip),
        ToolbarHit::Button(ToolbarButton::Text) => Cow::Borrowed(v4.text_tip),
        ToolbarHit::Button(ToolbarButton::Sticker) => Cow::Borrowed(v4.sticker_tip),
        ToolbarHit::Button(ToolbarButton::Emoji) => Cow::Borrowed(v4.emoji_tip),
        ToolbarHit::Button(ToolbarButton::Mosaic) => Cow::Owned(format!("{}  M", ui.mosaic)),
        ToolbarHit::Button(ToolbarButton::Highlight) => Cow::Owned(format!("{}  H", v3.highlight)),
        ToolbarHit::Button(ToolbarButton::Loupe) => Cow::Borrowed(v4.loupe_tip),
        ToolbarHit::Button(ToolbarButton::Backdrop) => Cow::Borrowed(v6.backdrop_tip),
        ToolbarHit::Button(ToolbarButton::Aspect) => Cow::Borrowed(v6.aspect_tip),
        ToolbarHit::Button(ToolbarButton::Undo) => {
            let mod_key = if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Ctrl"
            };
            Cow::Owned(format!("{}  {mod_key}+Z", ui.undo))
        }
        ToolbarHit::Button(ToolbarButton::Redo) => {
            let mod_key = if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Ctrl"
            };
            Cow::Owned(format!("{}  Shift+{mod_key}+Z", ui.redo))
        }
        ToolbarHit::Button(ToolbarButton::Ocr) => Cow::Borrowed(v4.ocr_tip),
        ToolbarHit::Button(ToolbarButton::Scroll) => Cow::Borrowed(v4.scroll_tip),
        ToolbarHit::Button(ToolbarButton::Pin) => Cow::Owned(format!("{}  P", ui.pin)),
        ToolbarHit::Button(ToolbarButton::Save) => {
            Cow::Owned(format!("{}  S / Shift+Enter", ui.save))
        }
        ToolbarHit::Button(ToolbarButton::SaveOptimized) => Cow::Borrowed(v6.save_optimized_tip),
        ToolbarHit::Button(ToolbarButton::Cancel) => Cow::Owned(format!("{}  Esc", ui.cancel)),
        ToolbarHit::Button(ToolbarButton::Copy) => Cow::Owned(format!("{}  Enter", ui.copy)),
        ToolbarHit::Button(ToolbarButton::External(idx)) => {
            let name = state
                .external_names
                .get(idx)
                .map_or("Plugin", String::as_str);
            Cow::Owned(name.to_string())
        }
        ToolbarHit::ShapeKind(idx) => {
            let kind_lbl = match idx {
                0 => v3.shape_rect,
                1 => v3.shape_rounded,
                2 => v3.shape_ellipse,
                3 => v3.shape_cloud,
                4 => v3.shape_stamp,
                _ => v3.shape_text,
            };
            Cow::Owned(format!("{kind_lbl} · {}", v3.shape_tip))
        }
        ToolbarHit::ShapeTextBox => Cow::Borrowed(v3.shape_tip),
        ToolbarHit::ArrowStyleKind(st) => {
            let kind_lbl = match st {
                ArrowStyle::Single => v4.arrow_single,
                ArrowStyle::Double => v4.arrow_double,
                ArrowStyle::Line => v4.arrow_line,
            };
            Cow::Owned(format!("{kind_lbl} · Tab"))
        }
        ToolbarHit::ShapeBoxKind(k) => {
            let kind_lbl = match k {
                AnnotateShapeKind::Rect => v4.shape_box_rect,
                AnnotateShapeKind::Ellipse => v4.shape_box_ellipse,
            };
            Cow::Owned(format!("{kind_lbl} · Tab"))
        }
        ToolbarHit::ShapeBoxFilled(filled) => Cow::Borrowed(if filled {
            v6.shape_filled_tip
        } else {
            v6.shape_outline_tip
        }),
        ToolbarHit::ShapeBoxWidth(_) | ToolbarHit::ShapeBoxFreeWidth => {
            Cow::Borrowed(v4.shape_box_tip)
        }
        ToolbarHit::MarkerStyleMode(st) => {
            let lbl = match st {
                MarkerStyle::Highlight => v6.marker_style_highlight,
                MarkerStyle::Wave => v6.marker_style_wave,
                MarkerStyle::Underline => v6.marker_style_underline,
            };
            Cow::Owned(format!("{lbl} · Tab"))
        }
        ToolbarHit::MarkerWidth(_) | ToolbarHit::MarkerFreeWidth => Cow::Borrowed(v6.marker_tip),
        ToolbarHit::MarkerTextSnap => Cow::Borrowed(v6.marker_text_snap_tip),
        ToolbarHit::CounterDec | ToolbarHit::CounterInc | ToolbarHit::CounterValuePill => {
            Cow::Owned(format!(
                "{} #{}",
                v6.counter_label, state.counter_next_number
            ))
        }
        ToolbarHit::CounterSize(_) => Cow::Borrowed(v6.counter_tip),
        ToolbarHit::BackdropStyle(BackdropStyle::None) => Cow::Borrowed(v6.backdrop_none),
        ToolbarHit::BackdropStyle(BackdropStyle::SelfBlur) => Cow::Borrowed(v6.backdrop_blur),
        ToolbarHit::BackdropStyle(_) => Cow::Borrowed(v6.backdrop_tip),
        ToolbarHit::BackdropPadStep(_) => Cow::Owned(format!(
            "{}: {}pt",
            v6.backdrop_padding,
            state.backdrop_padding_pt.round() as i32
        )),
        ToolbarHit::BackdropRadiusToggle => Cow::Owned(format!(
            "{} · R{}pt",
            v6.backdrop_tip,
            state.backdrop_corner_radius_pt.round() as i32
        )),
        ToolbarHit::AspectWidthField
        | ToolbarHit::AspectHeightField
        | ToolbarHit::AspectDropdownToggle => Cow::Borrowed(v6.aspect_tip),
        ToolbarHit::AspectSwap => Cow::Borrowed(v6.aspect_swap_tip),
        ToolbarHit::AspectPresetItem(p) => Cow::Borrowed(p.localized_label(state.locale)),
        ToolbarHit::TextStyleMode(st) => {
            let lbl = match st {
                TextStyle::Badge => v4.text_style_badge,
                TextStyle::Sticker => v4.text_style_sticker,
            };
            Cow::Owned(format!("{lbl} · Tab"))
        }
        ToolbarHit::TextFontSize(_) | ToolbarHit::TextFreeSize => Cow::Borrowed(v4.text_tip),
        ToolbarHit::StickerCallout(_) => Cow::Borrowed(v4.sticker_tip),
        ToolbarHit::StickerPointerToggle => Cow::Borrowed(v4.sticker_pointer_tip),
        ToolbarHit::EmojiPickerToggle | ToolbarHit::EmojiSize(_) | ToolbarHit::EmojiFreeSize => {
            Cow::Borrowed(v4.emoji_tip)
        }
        ToolbarHit::EmojiPickerItem(rel_idx) => {
            if let Some(ep) = &state.toolbar.emoji_picker
                && let Some(&em_str) = ep.visible_emojis.get(rel_idx)
                && let Some(e) = emojis::get(em_str)
            {
                Cow::Owned(e.name().to_string())
            } else {
                Cow::Borrowed(v4.emoji_tip)
            }
        }
        ToolbarHit::EmojiGroup(g) => {
            let name = if state.locale.is_zh() {
                match g {
                    0 => "表情与情绪",
                    1 => "人物与身体",
                    2 => "动物与自然",
                    3 => "食物与饮品",
                    4 => "旅行与地点",
                    5 => "活动",
                    6 => "物品",
                    7 => "符号",
                    _ => "旗帜",
                }
            } else {
                match g {
                    0 => "Smileys & Emotion",
                    1 => "People & Body",
                    2 => "Animals & Nature",
                    3 => "Food & Drink",
                    4 => "Travel & Places",
                    5 => "Activities",
                    6 => "Objects",
                    7 => "Symbols",
                    _ => "Flags",
                }
            };
            Cow::Borrowed(name)
        }
        ToolbarHit::MosaicMode(MosaicMode::Rect) => {
            Cow::Owned(format!("{} · {}  Tab", ui.mosaic_box, ui.mosaic_box_tip))
        }
        ToolbarHit::MosaicMode(MosaicMode::Brush) => Cow::Owned(format!(
            "{} · {}  Tab",
            ui.mosaic_brush, ui.mosaic_brush_tip
        )),
        ToolbarHit::ArrowFreeWidth | ToolbarHit::MosaicBlock(_) | ToolbarHit::MosaicFreeSize => {
            Cow::Borrowed(ui.mosaic_free)
        }
        ToolbarHit::HighlightRounded(rounded) => Cow::Owned(format!(
            "{} · {}",
            if rounded {
                v3.highlight_rounded
            } else {
                v3.highlight_sharp
            },
            v3.highlight_tip
        )),
        ToolbarHit::HighlightRadiusSlider => Cow::Owned(format!(
            "{} ({}px)",
            v4.highlight_radius_tip,
            state.highlight_corner_radius_pt.round() as i32
        )),
        ToolbarHit::HighlightOutline => Cow::Borrowed(v3.highlight_outline),
        ToolbarHit::HighlightOutlineColor(_) => Cow::Borrowed(v6.highlight_outline_color_tip),
        ToolbarHit::HighlightOutlineWidth(_) | ToolbarHit::HighlightOutlineFreeWidth => {
            Cow::Owned(format!(
                "{} ({}pt)",
                v6.highlight_outline_width_tip,
                format_compact_pt(state.highlight_outline_width_pt)
            ))
        }
        ToolbarHit::HighlightDimPreset(idx) => {
            let txt = match idx {
                0 => v3.highlight_soft,
                1 => v3.highlight_medium,
                _ => v3.highlight_deep,
            };
            Cow::Owned(format!("{txt} · {}", v3.highlight_tip))
        }
        ToolbarHit::LoupeDragToggle(mode) => {
            let m_txt = match mode {
                LoupeDragMode::Lens => v4.loupe_mode_lens,
                LoupeDragMode::Content => v4.loupe_mode_content,
            };
            Cow::Owned(format!("{m_txt} · Tab"))
        }
        ToolbarHit::LoupeZoom(_) | ToolbarHit::LoupeFreeRadius => {
            Cow::Owned(format!("{}  ({:.1}×)", v4.loupe_tip, state.loupe_zoom))
        }
        ToolbarHit::LoupeBorder(_) | ToolbarHit::LoupeFreeBorder => Cow::Owned(format!(
            "{}: {}px · {}",
            v4.loupe_border,
            state.loupe_border_pt.round() as i32,
            v4.loupe_tip
        )),
        ToolbarHit::Variant(v) => match v {
            ElementVariantHit::ArrowStyle(st) => Cow::Borrowed(match st {
                ArrowStyle::Single => v4.arrow_single,
                ArrowStyle::Double => v4.arrow_double,
                ArrowStyle::Line => v4.arrow_line,
            }),
            ElementVariantHit::ShapeKind(k) => Cow::Borrowed(match k {
                AnnotateShapeKind::Rect => v4.shape_box_rect,
                AnnotateShapeKind::Ellipse => v4.shape_box_ellipse,
            }),
            ElementVariantHit::ShapeFilled(filled) => Cow::Borrowed(if filled {
                v6.shape_filled_tip
            } else {
                v6.shape_outline_tip
            }),
            ElementVariantHit::StickerKind(_) => Cow::Borrowed(v4.sticker_tip),
            ElementVariantHit::StickerPointer => Cow::Borrowed(v4.sticker_pointer_tip),
            ElementVariantHit::TextStyle(st) => Cow::Borrowed(match st {
                TextStyle::Badge => v4.text_style_badge,
                TextStyle::Sticker => v4.text_style_sticker,
            }),
            ElementVariantHit::HighlightRounded(rounded) => Cow::Borrowed(if rounded {
                v3.highlight_rounded
            } else {
                v3.highlight_sharp
            }),
            ElementVariantHit::HighlightRadiusStep(_) => Cow::Owned(format!(
                "{} ({}px)",
                v4.highlight_radius_tip,
                state.highlight_corner_radius_pt.round() as i32
            )),
            ElementVariantHit::HighlightOutline => Cow::Borrowed(v3.highlight_outline),
            ElementVariantHit::HighlightOutlineColor(_) => {
                Cow::Borrowed(v6.highlight_outline_color_tip)
            }
            ElementVariantHit::HighlightOutlineWidth(_) => {
                Cow::Borrowed(v6.highlight_outline_width_tip)
            }
            ElementVariantHit::MarkerStyle(st) => Cow::Borrowed(match st {
                MarkerStyle::Highlight => v6.marker_style_highlight,
                MarkerStyle::Wave => v6.marker_style_wave,
                MarkerStyle::Underline => v6.marker_style_underline,
            }),
            ElementVariantHit::HighlightDim(idx) => Cow::Borrowed(match idx {
                0 => v3.highlight_soft,
                1 => v3.highlight_medium,
                _ => v3.highlight_deep,
            }),
            ElementVariantHit::LoupeDrag(mode) => Cow::Borrowed(match mode {
                LoupeDragMode::Lens => v4.loupe_mode_lens,
                LoupeDragMode::Content => v4.loupe_mode_content,
            }),
            ElementVariantHit::LoupeZoom(idx) => {
                let z = LOUPE_ZOOMS.get(idx).copied().unwrap_or(2.0);
                Cow::Owned(format!("{z:.1}×"))
            }
            ElementVariantHit::MosaicBlock(idx) => {
                let blk = MOSAIC_BLOCK_SIZES.get(idx).copied().unwrap_or(14);
                Cow::Owned(format!("{} {blk}px", ui.mosaic))
            }
            ElementVariantHit::CounterStep(_) => Cow::Borrowed(v6.counter_label),
            ElementVariantHit::EmojiSwap => Cow::Borrowed(v4.emoji_tip),
        },
        _ => return None,
    };

    let font_px = 11.0 * s;
    let (tw, th) = TextEngine::global().measure(&label, font_px, false);
    let pad_x = 9.0 * s;
    let pad_y = 4.5 * s;
    let tw_u = (tw + pad_x * 2.0).ceil() as u32;
    let th_u = (th + pad_y * 2.0).ceil() as u32;

    let main_r = state.toolbar.main_rect?;
    let center_x = hit_box.rect.x + i32::try_from(hit_box.rect.w).unwrap_or(0) / 2;
    let max_x = (i32::try_from(mon_w).unwrap_or(0) - i32::try_from(tw_u).unwrap_or(0) - 6).max(6);
    let tx = (center_x - i32::try_from(tw_u).unwrap_or(0) / 2).clamp(6, max_x);

    let gap = (8.0 * s).round() as i32;
    let min_y = ((state.safe_area_top_pt.max(0.0) * s).ceil() as i32 + 6).max(6);
    let mon_hi = i32::try_from(mon_h).unwrap_or(0);
    let sel = state.selection;
    let main_is_below_sel = sel.is_some_and(|sr| {
        let sel_bot = sr.y + i32::try_from(sr.h).unwrap_or(0);
        main_r.y >= sel_bot - (6.0 * s) as i32
    });

    let th_i = i32::try_from(th_u).unwrap_or(0);
    let pop_rect_opt = state
        .toolbar
        .emoji_picker
        .as_ref()
        .and_then(|ep| ep.popover_rect);
    let top_bar_y = state
        .toolbar
        .sub_rect
        .map_or(main_r.y, |sr| main_r.y.min(sr.y));
    let hit_in_emoji_picker = matches!(
        hovered,
        ToolbarHit::EmojiPickerItem(_)
            | ToolbarHit::EmojiGroup(_)
            | ToolbarHit::EmojiSearchBox
            | ToolbarHit::EmojiSearchClear
    );

    let hit_in_sub = !matches!(hovered, ToolbarHit::Button(_));
    let mut ty = if matches!(hovered, ToolbarHit::Variant(_))
        && let Some(vb) = &state.toolbar.variant_bar
    {
        let above_vb = vb.bar_rect.y - th_i - gap;
        let below_vb = vb.bar_rect.y + i32::try_from(vb.bar_rect.h).unwrap_or(0) + gap;
        if above_vb >= min_y {
            above_vb
        } else {
            below_vb.min(mon_hi - th_i - 6)
        }
    } else if hit_in_emoji_picker && let Some(pop_r) = pop_rect_opt {
        let below_pop = pop_r.y + i32::try_from(pop_r.h).unwrap_or(0) + gap;
        let above_bars = top_bar_y - th_i - gap;
        if below_pop + th_i <= mon_hi - 6 {
            below_pop
        } else if above_bars >= min_y {
            above_bars
        } else {
            (pop_r.y - th_i - gap).max(min_y)
        }
    } else if hit_in_sub {
        if let Some(sub_r) = state.toolbar.sub_rect {
            if state.toolbar.sub_placed_below {
                let below_sub = sub_r.y + i32::try_from(sub_r.h).unwrap_or(0) + gap;
                if below_sub + th_i <= mon_hi - 6 {
                    below_sub
                } else {
                    (main_r.y - th_i - gap).max(min_y)
                }
            } else {
                (sub_r.y - th_i - gap).max(min_y)
            }
        } else {
            (main_r.y - th_i - gap).max(min_y)
        }
    } else if !state.toolbar.sub_placed_below && state.toolbar.sub_rect.is_some() {
        let below_main = main_r.y + i32::try_from(main_r.h).unwrap_or(0) + gap;
        if below_main + th_i <= mon_hi - 6 {
            below_main
        } else {
            (main_r.y - th_i - gap).max(min_y)
        }
    } else if main_is_below_sel {
        let anchor_bot = match state.toolbar.sub_rect {
            Some(sub_r) if state.toolbar.sub_placed_below => {
                sub_r.y + i32::try_from(sub_r.h).unwrap_or(0)
            }
            _ => main_r.y + i32::try_from(main_r.h).unwrap_or(0),
        };
        let below_all = anchor_bot + gap;
        if below_all + th_i <= mon_hi - 6 {
            below_all
        } else if let Some(sr) = sel {
            let sel_bot = sr.y + i32::try_from(sr.h).unwrap_or(0);
            (sel_bot - th_i - (14.0 * s).round() as i32)
                .max(sr.y + (10.0 * s).round() as i32)
                .max(min_y)
        } else {
            (main_r.y - th_i - (16.0 * s).round() as i32).max(min_y)
        }
    } else {
        let above_main = main_r.y - th_i - (12.0 * s).round() as i32;
        if above_main >= min_y {
            above_main
        } else {
            (main_r.y + i32::try_from(main_r.h).unwrap_or(0) + gap).min(mon_hi - th_i - 6)
        }
    };

    // Emoji 选择器打开时, 若工具栏提示条与其重叠, 主动翻转至工具栏上方或选盘下方, 避免遮挡搜索框与表情网格
    if let Some(pop_r) = pop_rect_opt {
        let cand = PhysicalRect {
            x: tx,
            y: ty,
            w: tw_u,
            h: th_u,
        };
        let overlaps_pop = cand.x < pop_r.x + i32::try_from(pop_r.w).unwrap_or(0)
            && cand.x + i32::try_from(cand.w).unwrap_or(0) > pop_r.x
            && cand.y < pop_r.y + i32::try_from(pop_r.h).unwrap_or(0)
            && cand.y + i32::try_from(cand.h).unwrap_or(0) > pop_r.y;
        if overlaps_pop {
            let above_bars = top_bar_y - th_i - gap;
            let below_pop = pop_r.y + i32::try_from(pop_r.h).unwrap_or(0) + gap;
            if above_bars >= 6 {
                ty = above_bars;
            } else if below_pop + th_i <= mon_hi - 6 {
                ty = below_pop;
            }
        }
    }

    Some((
        PhysicalRect {
            x: tx,
            y: ty,
            w: tw_u,
            h: th_u,
        },
        label,
    ))
}

pub(super) fn format_compact_pt(val: f32) -> String {
    let rounded = (val * 10.0).round() / 10.0;
    if (rounded - rounded.round()).abs() < 0.05 {
        format!("{}", rounded.round() as i32)
    } else {
        format!("{rounded:.1}")
    }
}
