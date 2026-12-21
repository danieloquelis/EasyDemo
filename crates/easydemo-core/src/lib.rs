//! Platform-independent EasyDemo model and motion math.

pub mod camera;
pub mod captions;
pub mod cursor;
pub mod layout;
pub mod project;
pub mod speech;
pub mod spring;
pub mod style;
pub mod timeline;

pub use camera::{CameraFrame, CameraTrack};
pub use cursor::{Click, CursorFrame, CursorSample, CursorShape, CursorTrack, SmoothedCursor};
pub use layout::{OutputLayout, output_layout};
pub use project::{CaptureSource, Project, ProjectPaths, RecordingMeta, Rect};
pub use style::{AspectRatio, Background, CameraLayout, CameraStyle, SceneKind, CursorStyle, EditStyle, Rgba, WALLPAPERS};
pub use timeline::{Clip, Timeline, ZoomSegment, ZoomTarget};
