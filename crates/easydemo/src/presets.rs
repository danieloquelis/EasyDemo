//! Saved looks: the whole editor style under a name.

use std::path::PathBuf;

use easydemo_core::style::EditStyle;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Preset {
    pub name: String,
    pub style: EditStyle,
}

fn path() -> PathBuf {
    // Self-tests keep their presets next to their recordings.
    if let Some(dir) = std::env::var_os("EASYDEMO_LIBRARY") {
        return PathBuf::from(dir).join("presets.json");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/EasyDemo/presets.json")
}

pub fn load() -> Vec<Preset> {
    std::fs::read(path()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

pub fn save(presets: &[Preset]) -> anyhow::Result<()> {
    let p = path();
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(p, serde_json::to_vec_pretty(presets)?)?;
    Ok(())
}

/// First free "Preset N".
pub fn next_name(presets: &[Preset]) -> String {
    (1..).map(|n| format!("Preset {n}")).find(|n| presets.iter().all(|p| p.name != *n)).unwrap_or_default()
}

/// Apply a preset, keeping what belongs to this recording.
pub fn apply(preset: &Preset, style: &mut EditStyle) {
    let crop = style.screen_crop;
    *style = preset.style.clone();
    style.screen_crop = crop;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applying_keeps_the_recordings_crop() {
        let mut style = EditStyle { screen_crop: [0.1, 0.1, 0.9, 0.9], ..Default::default() };
        let p = Preset { name: "A".into(), style: EditStyle { padding: 0.2, ..Default::default() } };
        apply(&p, &mut style);
        assert_eq!((style.padding, style.screen_crop), (0.2, [0.1, 0.1, 0.9, 0.9]));
        assert_eq!(next_name(&[Preset { name: "Preset 1".into(), ..p }]), "Preset 2");
    }
}
