//! Where the pointer is, whether the button is down and what it looks like.

use easydemo_core::cursor::CursorShape;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSORINFO, GetCursorInfo, GetSystemMetrics, HCURSOR, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENS,
    IDC_SIZEWE, LoadCursorW, SM_SWAPBUTTON,
};

pub struct Pointer {
    known: Vec<(HCURSOR, CursorShape)>,
    swapped: bool,
}

impl Pointer {
    pub fn new() -> Self {
        // Apps use the shared system pointers, so the handles say which one is showing.
        let known = [
            (IDC_ARROW, CursorShape::Arrow),
            (IDC_IBEAM, CursorShape::IBeam),
            (IDC_HAND, CursorShape::PointingHand),
            (IDC_SIZEALL, CursorShape::OpenHand),
            (IDC_CROSS, CursorShape::Crosshair),
            (IDC_SIZEWE, CursorShape::ResizeLeftRight),
            (IDC_SIZENS, CursorShape::ResizeUpDown),
        ]
        .into_iter()
        .filter_map(|(id, shape)| unsafe { LoadCursorW(None, id) }.ok().map(|h| (h, shape)))
        .collect();
        Self { known, swapped: unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 }
    }

    /// Position in pixels, whether the main button is down, and the shape.
    pub fn now(&self) -> Option<(POINT, bool, CursorShape)> {
        let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        unsafe { GetCursorInfo(&mut info) }.ok()?;
        let shape = self.known.iter().find(|(h, _)| *h == info.hCursor).map_or(CursorShape::Arrow, |(_, s)| *s);
        let button = if self.swapped { VK_RBUTTON } else { VK_LBUTTON };
        let down = unsafe { GetAsyncKeyState(button.0.into()) } as u16 & 0x8000 != 0;
        Some((info.ptScreenPos, down, shape))
    }
}
