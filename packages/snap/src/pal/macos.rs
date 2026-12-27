#![allow(unsafe_code)]

mod accessibility;
mod capture;
mod clipboard;
mod imaging;
mod tcc;
#[cfg(test)]
mod tests;
mod window;

use std::ffi::c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
    fn CFGetTypeID(cf: *const c_void) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFDataGetBytePtr(the_data: *const c_void) -> *const u8;
    fn CFDataGetLength(the_data: *const c_void) -> isize;
}

struct CfGuard(*const c_void);

impl Drop for CfGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` 由 Create/Copy 规则拥有 +1 引用计数.
            unsafe { CFRelease(self.0) };
        }
    }
}

pub use accessibility::ui_element_at_logical_pt;
pub use capture::{
    CapturedCgDisplay, capture_isolated_window_macos, capture_macos_cg_displays,
    capture_macos_cg_displays_below_window, capture_macos_cg_displays_excluding_self,
    capture_macos_rect_rgba_into, capture_macos_rect_rgba_local_into,
    collect_visible_windows_macos, cursor_logical_position, list_display_summaries_macos,
    query_macos_active_display_metas, warmup_macos_sck_capture,
};
pub use clipboard::{
    check_clipboard_ready_macos, copy_image_to_clipboard_macos, copy_text_to_clipboard_macos,
    read_text_from_clipboard_macos,
};
pub use imaging::{
    box_blur_rgba_in_place, clear_blur_scratch, downscale_rgba_accelerated, encode_fast_png_macos,
    install_macos_app_icon,
};
pub use tcc::{
    canonical_binary_path, detect_tcc_host_app, has_accessibility_permission,
    has_screen_recording_permission, macos_window_corner_radius_pt,
    open_accessibility_permission_flow, open_screen_recording_permission_flow,
    request_accessibility_permission_prompt, request_screen_recording_permission, reveal_in_finder,
    system_preferred_language,
};
pub use window::{
    MacosAppNapGuard, MacosGlobalEscMonitor, activate_current_app_macos,
    activate_macos_overlay_window, attach_fast_freeze_layer, detach_fast_freeze_layer,
    enforce_macos_overlay_frame, hide_macos_overlay_window,
    order_front_macos_overlay_without_activating, prepare_macos_overlay_window,
    reset_macos_overlay_layer, restore_macos_overlay_frame, reveal_macos_overlay_window,
    set_macos_overlay_ime_mode, set_macos_overlay_window_opaque,
};

#[cfg(test)]
pub(crate) use window::{OVERLAY_IME_WINDOW_LEVEL, OVERLAY_NORMAL_WINDOW_LEVEL};
