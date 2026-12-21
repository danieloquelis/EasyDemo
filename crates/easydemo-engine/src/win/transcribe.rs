//! Captions from speech. Not written yet: no language is offered, so the app hides them.

use anyhow::bail;
use easydemo_core::project::ProjectPaths;
use easydemo_core::captions::Word;

pub fn permission() -> Option<bool> {
    Some(true)
}

pub fn request_permission() -> bool {
    true
}

pub fn languages() -> Vec<(String, String)> {
    Vec::new()
}

pub fn default_language(_available: &[(String, String)]) -> Option<String> {
    None
}

pub fn transcribe(_paths: &ProjectPaths, _lang: &str, _progress: impl FnMut(f32) -> bool) -> anyhow::Result<Vec<Word>> {
    bail!("captions aren't supported on Windows yet")
}
