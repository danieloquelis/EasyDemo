//! Person mask and face position. Not written yet.

use anyhow::bail;

use crate::render::{Mask, Picture};

pub struct PersonMask {}

impl PersonMask {
    pub fn new() -> anyhow::Result<Self> {
        bail!("removing the background isn't supported on Windows yet")
    }

    pub fn mask(&mut self, _frame: &Picture) -> anyhow::Result<Mask> {
        bail!("no person mask")
    }
}

pub struct FaceFinder {}

impl FaceFinder {
    pub fn new() -> anyhow::Result<Self> {
        bail!("finding faces isn't supported on Windows yet")
    }

    /// Center and height of the largest face, 0..1 with a top-left origin.
    pub fn largest(&mut self, _frame: &Picture) -> Option<(f32, f32, f32)> {
        None
    }
}
