/// 各操作系统原生视觉设计 Token (macOS Vibrancy / Windows Fluent Acrylic / Linux Adwaita OSD).
#[derive(Debug, Clone, Copy)]
pub struct PlatformTheme {
    pub blur_radius_pt: f32,
    pub panel_tint: [u8; 4],
    pub sub_panel_tint: [u8; 4],
    pub tooltip_tint: [u8; 4],
    pub panel_inner_rim: [u8; 4],
    pub panel_outer_hairline: [u8; 4],
    pub divider: [u8; 4],
    pub shadow_alpha: u8,
    pub toolbar_radius_pt: f32,
    pub sub_radius_pt: f32,
    pub button_radius_pt: f32,
    pub badge_radius_pt: f32,
    pub magnifier_radius_pt: f32,
    pub window_snap_radius_pt: f32,
    pub element_snap_radius_pt: f32,
    pub window_snap_border: [u8; 4],
    pub window_snap_shadow: [u8; 4],
    pub accent: [u8; 4],
    pub confirm: [u8; 4],
    pub danger: [u8; 4],
    pub hover_fill: [u8; 4],
    pub icon_fg: [u8; 4],
    pub icon_disabled: [u8; 4],
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub ui_font_paths: &'static [&'static str],
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub mono_font_paths: &'static [&'static str],
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub cjk_font_paths: &'static [&'static str],
}

impl PlatformTheme {
    #[allow(dead_code)]
    #[must_use]
    pub fn macos() -> Self {
        #[cfg(target_os = "macos")]
        let window_snap_radius_pt = crate::pal::macos::macos_window_corner_radius_pt();
        #[cfg(not(target_os = "macos"))]
        let window_snap_radius_pt = 10.0;
        Self {
            blur_radius_pt: 12.0,
            panel_tint: [30, 30, 34, 206],
            sub_panel_tint: [34, 34, 38, 214],
            tooltip_tint: [28, 28, 32, 224],
            panel_inner_rim: [255, 255, 255, 42],
            panel_outer_hairline: [0, 0, 0, 110],
            divider: [255, 255, 255, 36],
            shadow_alpha: 72,
            toolbar_radius_pt: 12.0,
            sub_radius_pt: 10.0,
            button_radius_pt: 8.0,
            badge_radius_pt: 7.0,
            magnifier_radius_pt: 11.0,
            window_snap_radius_pt,
            element_snap_radius_pt: 4.0,
            window_snap_border: [255, 255, 255, 224],
            window_snap_shadow: [0, 0, 0, 120],
            accent: [10, 132, 255, 255],
            confirm: [48, 209, 88, 240],
            danger: [255, 69, 58, 255],
            hover_fill: [255, 255, 255, 28],
            icon_fg: [245, 245, 247, 255],
            icon_disabled: [120, 120, 128, 255],
            ui_font_paths: &[
                "/System/Library/Fonts/SFNS.ttf",
                "/System/Library/Fonts/SFCompact.ttf",
                "/System/Library/Fonts/HelveticaNeue.ttc",
            ],
            mono_font_paths: &[
                "/System/Library/Fonts/SFNSMono.ttf",
                "/System/Library/Fonts/Menlo.ttc",
            ],
            cjk_font_paths: &[
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
                "/System/Library/Fonts/STHeiti Medium.ttc",
                "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            ],
        }
    }

    #[allow(dead_code)]
    #[must_use]
    pub const fn windows() -> Self {
        Self {
            blur_radius_pt: 14.0,
            panel_tint: [32, 32, 36, 218],
            sub_panel_tint: [36, 36, 40, 224],
            tooltip_tint: [32, 32, 36, 232],
            panel_inner_rim: [255, 255, 255, 34],
            panel_outer_hairline: [0, 0, 0, 120],
            divider: [255, 255, 255, 30],
            shadow_alpha: 68,
            toolbar_radius_pt: 8.0,
            sub_radius_pt: 8.0,
            button_radius_pt: 5.0,
            badge_radius_pt: 5.0,
            magnifier_radius_pt: 8.0,
            window_snap_radius_pt: 8.0,
            element_snap_radius_pt: 4.0,
            window_snap_border: [255, 255, 255, 228],
            window_snap_shadow: [0, 0, 0, 126],
            accent: [0, 120, 212, 255],
            confirm: [16, 185, 129, 240],
            danger: [239, 68, 68, 255],
            hover_fill: [255, 255, 255, 24],
            icon_fg: [248, 250, 252, 255],
            icon_disabled: [125, 128, 136, 255],
            ui_font_paths: &[
                "C:\\Windows\\Fonts\\segoeui.ttf",
                "C:\\Windows\\Fonts\\arial.ttf",
            ],
            mono_font_paths: &[
                "C:\\Windows\\Fonts\\consola.ttf",
                "C:\\Windows\\Fonts\\CascadiaMono.ttf",
            ],
            cjk_font_paths: &[
                "C:\\Windows\\Fonts\\msyh.ttc",
                "C:\\Windows\\Fonts\\simhei.ttf",
            ],
        }
    }

    #[allow(dead_code)]
    #[must_use]
    pub const fn linux() -> Self {
        Self {
            blur_radius_pt: 10.0,
            panel_tint: [34, 34, 38, 226],
            sub_panel_tint: [38, 38, 42, 232],
            tooltip_tint: [30, 30, 34, 236],
            panel_inner_rim: [255, 255, 255, 30],
            panel_outer_hairline: [0, 0, 0, 130],
            divider: [255, 255, 255, 32],
            shadow_alpha: 64,
            toolbar_radius_pt: 14.0,
            sub_radius_pt: 12.0,
            button_radius_pt: 9.0,
            badge_radius_pt: 8.0,
            magnifier_radius_pt: 10.0,
            window_snap_radius_pt: 12.0,
            element_snap_radius_pt: 4.0,
            window_snap_border: [255, 255, 255, 228],
            window_snap_shadow: [0, 0, 0, 126],
            accent: [53, 132, 228, 255],
            confirm: [46, 194, 126, 240],
            danger: [224, 27, 36, 255],
            hover_fill: [255, 255, 255, 24],
            icon_fg: [246, 245, 244, 255],
            icon_disabled: [130, 130, 138, 255],
            ui_font_paths: &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
            ],
            mono_font_paths: &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
                "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
            ],
            cjk_font_paths: &[
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            ],
        }
    }

    #[must_use]
    pub fn native() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::macos()
        }
        #[cfg(target_os = "windows")]
        {
            Self::windows()
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            Self::linux()
        }
    }
}
