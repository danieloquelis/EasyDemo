//! Recording. Not written yet.

use std::path::Path;
use std::time::Duration;

use anyhow::bail;
use easydemo_core::project::Project;

use crate::capture::RecordOptions;

pub struct Recorder {
    opts: RecordOptions,
}

impl Recorder {
    pub fn start(_opts: RecordOptions) -> anyhow::Result<Self> {
        bail!("recording isn't supported on Windows yet")
    }

    pub fn elapsed(&self) -> Duration {
        Duration::ZERO
    }

    pub fn frames(&self) -> u64 {
        0
    }

    pub fn project_dir(&self) -> &Path {
        &self.opts.project_dir
    }

    pub fn stop(self) -> anyhow::Result<Project> {
        bail!("not recording")
    }

    pub fn cancel(self) {}
}
