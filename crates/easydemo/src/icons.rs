//! Built-in SVG icon set (24×24, stroke-based) served through GPUI's asset source.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

const OPEN: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"##;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Display,
    Window,
    Area,
    Device,
    Camera,
    CameraOff,
    Mic,
    MicOff,
    ScreenAudio,
    ScreenAudioOff,
    Folder,
    Settings,
    ChevronDown,
    ChevronRight,
    ChevronLeft,
    Close,
    Check,
    Record,
    Stop,
    Pause,
    Play,
    Restart,
    Trash,
    Scissors,
    ZoomIn,
    ZoomOut,
    Cursor,
    Image,
    Undo,
    Redo,
    Export,
    Sparkles,
    Background,
    Speaker,
    Plus,
    SkipBack,
    SkipForward,
    Crop,
    Layout,
    Star,
    Shuffle,
    Target,
    Wand,
    CameraLayout,
    PersonFrame,
    Motion,
    Speed,
    SplitView,
    PersonCut,
    PersonFull,
    PersonOff,
    Captions,
}

impl Icon {
    pub fn path(self) -> SharedString {
        format!("icons/{:?}.svg", self).into()
    }

    fn body(self) -> &'static str {
        match self {
            Icon::Display => r##"<rect x="2.5" y="4.5" width="19" height="14" rx="3"/><path d="M6.5 14.5h11" stroke-width="2.4"/>"##,
            Icon::Window => r##"<rect x="2.5" y="4.5" width="19" height="15" rx="3"/><path d="M2.5 9h19"/><circle cx="5.6" cy="6.8" r=".4" fill="#fff"/><circle cx="7.6" cy="6.8" r=".4" fill="#fff"/><circle cx="9.6" cy="6.8" r=".4" fill="#fff"/>"##,
            Icon::Area => r##"<path d="M4 8V6a2 2 0 0 1 2-2h2M16 4h2a2 2 0 0 1 2 2v2M20 16v2a2 2 0 0 1-2 2h-2M8 20H6a2 2 0 0 1-2-2v-2M11 4h2M11 20h2M4 11v2M20 11v2"/>"##,
            Icon::Device => r##"<rect x="6.5" y="2.5" width="11" height="19" rx="2.5"/><path d="M9 6.5h.01M12 6.5h.01M15 6.5h.01M9 9.5h.01M12 9.5h.01M15 9.5h.01M9 12.5h.01M12 12.5h.01M15 12.5h.01M9 15.5h.01M12 15.5h.01M15 15.5h.01" stroke-width="1.6"/><path d="M10.5 19h3"/>"##,
            Icon::Camera => r##"<rect x="2.5" y="6.5" width="13" height="11" rx="2.5"/><path d="M15.5 10.5l6-3.5v10l-6-3.5"/>"##,
            Icon::CameraOff => r##"<path d="M9 6.5h4a2.5 2.5 0 0 1 2.5 2.5v1.5l6-3.5v10l-3.2-1.9M15.5 15v.5a2.5 2.5 0 0 1-2.5 2.5H5a2.5 2.5 0 0 1-2.5-2.5V9A2.5 2.5 0 0 1 5 6.5"/><path d="M3 3l18 18"/>"##,
            Icon::Mic => r##"<rect x="9" y="2.5" width="6" height="12" rx="3"/><path d="M5.5 11a6.5 6.5 0 0 0 13 0M12 17.5v4"/>"##,
            Icon::MicOff => r##"<path d="M15 9.5V5.5a3 3 0 0 0-5.8-1.1M9 9v2.5a3 3 0 0 0 4.9 2.3M18.5 11a6.5 6.5 0 0 1-.9 3.3M5.5 11a6.5 6.5 0 0 0 10.4 5.2M12 17.5v4M3 3l18 18"/>"##,
            Icon::ScreenAudio => r##"<rect x="2.5" y="3.5" width="19" height="14" rx="2.5"/><path d="M8 21h8M12 17.5V21"/><path d="M11 13.2V7.5l4-1v5"/><circle cx="9.7" cy="13.2" r="1.4"/><circle cx="13.7" cy="11.5" r="1.4"/>"##,
            Icon::ScreenAudioOff => r##"<rect x="2.5" y="3.5" width="19" height="14" rx="2.5"/><path d="M8 21h8M12 17.5V21M3 3l18 18"/>"##,
            Icon::Folder => r##"<path d="M3 7.5A2.5 2.5 0 0 1 5.5 5h3.6l2 2.2h7.4A2.5 2.5 0 0 1 21 9.7v7.8a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5z"/>"##,
            Icon::Settings => r##"<circle cx="12" cy="12" r="3"/><path d="M12 2.5v2.2M12 19.3v2.2M4.6 4.6l1.6 1.6M17.8 17.8l1.6 1.6M2.5 12h2.2M19.3 12h2.2M4.6 19.4l1.6-1.6M17.8 6.2l1.6-1.6"/><circle cx="12" cy="12" r="7"/>"##,
            Icon::ChevronDown => r##"<path d="M6 9l6 6 6-6"/>"##,
            Icon::ChevronRight => r##"<path d="M9 6l6 6-6 6"/>"##,
            Icon::ChevronLeft => r##"<path d="M15 6l-6 6 6 6"/>"##,
            Icon::Close => r##"<path d="M6.5 6.5l11 11M17.5 6.5l-11 11" stroke-width="2.6"/>"##,
            Icon::Check => r##"<path d="M5 12.5l4.5 4.5L19 7.5" stroke-width="2.2"/>"##,
            Icon::Record => r##"<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="4.5" fill="#fff"/>"##,
            Icon::Stop => r##"<rect x="6" y="6" width="12" height="12" rx="2.5" fill="#fff"/>"##,
            Icon::Pause => r##"<rect x="6.5" y="5" width="3.5" height="14" rx="1" fill="#fff"/><rect x="14" y="5" width="3.5" height="14" rx="1" fill="#fff"/>"##,
            Icon::Play => r##"<path d="M8 5.5v13l10.5-6.5z" fill="#fff"/>"##,
            Icon::Restart => r##"<path d="M3.5 12a8.5 8.5 0 1 0 2.6-6.1M3.5 3.5v4.5H8"/>"##,
            Icon::Trash => r##"<path d="M4 6.5h16M9.5 6.5V4.5h5v2M6.5 6.5l1 13h9l1-13M10 10.5v6M14 10.5v6"/>"##,
            Icon::Scissors => r##"<circle cx="6" cy="6.5" r="2.8"/><circle cx="6" cy="17.5" r="2.8"/><path d="M8.3 8.2L20 17.5M8.3 15.8L20 6.5"/>"##,
            Icon::ZoomIn => r##"<circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5l5 5M10.5 7.5v6M7.5 10.5h6"/>"##,
            Icon::ZoomOut => r##"<circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5l5 5M7.5 10.5h6"/>"##,
            Icon::Cursor => r##"<path d="M6 3.5v15.5l4.2-4 2.8 6.3 2.8-1.2-2.8-6.2h5.8z" fill="#fff"/>"##,
            Icon::Image => r##"<rect x="3" y="4" width="18" height="16" rx="3"/><circle cx="9" cy="9.5" r="1.8"/><path d="M21 16l-5-5-9 9"/>"##,
            Icon::Undo => r##"<path d="M9 14L4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 0 11H11"/>"##,
            Icon::Redo => r##"<path d="M15 14l5-5-5-5"/><path d="M20 9H9.5a5.5 5.5 0 0 0 0 11H13"/>"##,
            Icon::Export => r##"<path d="M12 15V3.5M7.5 8L12 3.5 16.5 8"/><path d="M8 11H6.5A2.5 2.5 0 0 0 4 13.5v5A2.5 2.5 0 0 0 6.5 21h11a2.5 2.5 0 0 0 2.5-2.5v-5a2.5 2.5 0 0 0-2.5-2.5H16"/>"##,
            Icon::Sparkles => r##"<path d="M10 3.5l1.6 4.4 4.4 1.6-4.4 1.6L10 15.5l-1.6-4.4L4 9.5l4.4-1.6zM18 14l.8 2.2 2.2.8-2.2.8L18 20l-.8-2.2-2.2-.8 2.2-.8z"/>"##,
            Icon::Background => r##"<rect x="3" y="3" width="18" height="18" rx="3"/><rect x="7" y="7.5" width="10" height="9" rx="1.5"/>"##,
            Icon::Speaker => r##"<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z"/><path d="M15.5 9a4 4 0 0 1 0 6M18 6.5a7.5 7.5 0 0 1 0 11"/>"##,
            Icon::Plus => r##"<path d="M12 5v14M5 12h14"/>"##,
            Icon::SkipBack => r##"<path d="M6.5 5.5v13" stroke-width="2.2"/><path d="M18.5 5.5v13L9 12z"/>"##,
            Icon::SkipForward => r##"<path d="M17.5 5.5v13" stroke-width="2.2"/><path d="M5.5 5.5v13L15 12z"/>"##,
            Icon::Crop => r##"<path d="M6.5 2.5v14a1 1 0 0 0 1 1h14M2.5 6.5h14a1 1 0 0 1 1 1v14"/>"##,
            Icon::Layout => r##"<rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="M9 4.5v15"/>"##,
            Icon::Star => r##"<path d="M12 3.5l2.6 5.4 5.9.8-4.3 4.1 1 5.8L12 16.8l-5.2 2.8 1-5.8L3.5 9.7l5.9-.8z"/>"##,
            Icon::Shuffle => r##"<path d="M16.5 4.5l3 3-3 3M3.5 7.5h4.2c1.7 0 3.2.9 4.1 2.3l.6 1M19.5 7.5h-3.8a4.8 4.8 0 0 0-4.1 2.3l-2.2 3.6a4.8 4.8 0 0 1-4.1 2.3H3.5M16.5 13.5l3 3-3 3M19.5 16.5h-3.8a4.8 4.8 0 0 1-3.6-1.6"/>"##,
            Icon::Target => r##"<circle cx="12" cy="12" r="8"/><circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3"/>"##,
            Icon::Wand => r##"<path d="M4 20L15.5 8.5M14 4v3M12.5 5.5h3M19 9.5v3M17.5 11h3M17.5 3.5l1 1"/>"##,
            Icon::CameraLayout => r##"<path d="M12 18.5H5A2.5 2.5 0 0 1 2.5 16V7A2.5 2.5 0 0 1 5 4.5h12A2.5 2.5 0 0 1 19.500 7v3"/><circle cx="18" cy="14.500" r="1.800" fill="#fff"/><path d="M14.500 20.500a3.500 3 0 0 1 7 0z" fill="#fff"/>"##,
            Icon::PersonFrame => r##"<path d="M4 8V6a2 2 0 0 1 2-2h2M16 4h2a2 2 0 0 1 2 2v2M20 16v2a2 2 0 0 1-2 2h-2M8 20H6a2 2 0 0 1-2-2v-2"/><circle cx="12" cy="10" r="2" fill="#fff"/><path d="M8 16.200a4 3.200 0 0 1 8 0z" fill="#fff"/>"##,
            Icon::SplitView => r##"<rect x="2.500" y="5" width="19" height="14" rx="2.500"/><path d="M14 5v14"/>"##,
            Icon::PersonCut => r##"<path d="M4 6h.01M8 4h.01M16 4h.01M20 6h.01M4 10h.01M20 10h.01M4 14h.01M20 14h.01M12 4h.01" stroke-width="2"/><circle cx="12" cy="10.500" r="2.600" fill="#fff"/><path d="M6 20a6 5 0 0 1 12 0z" fill="#fff"/>"##,
            Icon::PersonFull => r##"<rect x="2.500" y="4.500" width="19" height="15" rx="2.500"/><circle cx="12" cy="10.500" r="2" fill="#fff"/><path d="M7.500 17a4.500 3.500 0 0 1 9 0z" fill="#fff"/>"##,
            Icon::PersonOff => r##"<circle cx="12" cy="8" r="3.500"/><path d="M5 20a7 6 0 0 1 14 0M3 3l18 18"/>"##,
            Icon::Captions => r##"<rect x="2.500" y="4.500" width="19" height="15" rx="3"/><path d="M6.500 11.500h5M14.500 11.500h3M6.500 15.500h2.500M12 15.500h5.500"/>"##,
            Icon::Motion => r##"<circle cx="5.500" cy="5.500" r="2"/><circle cx="18.500" cy="18.500" r="2"/><path d="M7.500 5.500h5a4 4 0 0 1 1 7.800l-3 1a2.200 2.200 0 0 0 .6 4.200h5.400"/>"##,
            Icon::Speed => r##"<path d="M3 7h6M2 12h5M3 17h6"/><path d="M10.500 4.500v13l3.500-3.200 2.200 4.700 2.200-1-2.200-4.700h4.600z" fill="#fff"/>"##,
        }
    }

    pub const ALL: &'static [Icon] = &[
        Icon::Display, Icon::Window, Icon::Area, Icon::Device, Icon::Camera, Icon::CameraOff, Icon::Mic,
        Icon::MicOff, Icon::ScreenAudio, Icon::ScreenAudioOff, Icon::Folder, Icon::Settings, Icon::ChevronDown,
        Icon::ChevronRight, Icon::ChevronLeft, Icon::Close, Icon::Check, Icon::Record, Icon::Stop, Icon::Pause,
        Icon::Play, Icon::Restart, Icon::Trash, Icon::Scissors, Icon::ZoomIn, Icon::ZoomOut, Icon::Cursor,
        Icon::Image, Icon::Undo, Icon::Redo, Icon::Export, Icon::Sparkles, Icon::Background, Icon::Speaker,
        Icon::Plus, Icon::SkipBack, Icon::SkipForward, Icon::Crop, Icon::Layout, Icon::Star, Icon::Shuffle,
        Icon::Target, Icon::Wand, Icon::CameraLayout, Icon::PersonFrame, Icon::Motion, Icon::Speed, Icon::SplitView, Icon::PersonCut, Icon::PersonFull, Icon::PersonOff, Icon::Captions,
    ];
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let Some(name) = path.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg")) else {
            return Ok(None);
        };
        let Some(icon) = Icon::ALL.iter().find(|i| format!("{i:?}") == name) else {
            return Ok(None);
        };
        Ok(Some(Cow::Owned(format!("{OPEN}{}</svg>", icon.body()).into_bytes())))
    }

    fn list(&self, _path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Icon::ALL.iter().map(|i| i.path()).collect())
    }
}

pub fn icon(i: Icon) -> gpui::Svg {
    gpui::svg().path(i.path())
}
