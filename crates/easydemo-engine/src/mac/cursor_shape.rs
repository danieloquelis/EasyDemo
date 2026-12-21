//! Cursor shape detection and window-frame tracking helpers for the cursor sampler.

use easydemo_core::cursor::CursorShape;
use easydemo_core::project::Rect;
use objc2_core_foundation::{CFArray, CFDictionary, CFRetained, CGRect};
use objc2_core_graphics::{
    CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowBounds,
};

/// Detects the current system cursor shape.
///
/// macOS offers no public API to read another process's cursor, so this currently always
/// reports the arrow; the renderer draws its own high-resolution cursor anyway.
pub struct ShapeDetector;

impl ShapeDetector {
    pub fn new() -> Self {
        Self
    }
    pub fn current(&self) -> CursorShape {
        CursorShape::Arrow
    }
}

impl Default for ShapeDetector {
    fn default() -> Self {
        Self::new()
    }
}

/// Current frame of a window in global points (top-left origin).
pub fn window_frame(window_id: u32) -> Option<Rect> {
    let arr: CFRetained<CFArray> = CGWindowListCopyWindowInfo(CGWindowListOption::OptionIncludingWindow, window_id)?;
    if arr.count() < 1 {
        return None;
    }
    unsafe {
        let item = arr.value_at_index(0) as *const CFDictionary;
        if item.is_null() {
            return None;
        }
        let dict = &*item;
        let key = kCGWindowBounds as *const _ as *const std::ffi::c_void;
        let bounds = dict.value(key) as *const CFDictionary;
        if bounds.is_null() {
            return None;
        }
        let mut r = CGRect::default();
        if CGRectMakeWithDictionaryRepresentation(Some(&*bounds), &mut r) {
            return Some(Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height));
        }
    }
    None
}
