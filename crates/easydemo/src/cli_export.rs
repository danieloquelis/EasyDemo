use std::path::PathBuf;
use std::time::Instant;

use anyhow::Context as _;
use easydemo_core::project::Project;
use easydemo_engine::export::{ExportOptions, export as run_export, render_png};
use easydemo_engine::media::writer::VideoCodec;

use crate::cli::{flag, has};

pub fn export(args: &[String]) -> anyhow::Result<()> {
    let dir = PathBuf::from(args.first().context("usage: export PROJECT_DIR [--out FILE]")?);
    let project = Project::load(&dir)?;
    let out = flag(args, "--out").map(PathBuf::from).unwrap_or_else(|| dir.with_extension("mp4"));
    let mut opts = ExportOptions::new(out.clone());
    if let Some(h) = flag(args, "--height") {
        opts.height = h.parse()?;
    }
    if let Some(f) = flag(args, "--fps") {
        opts.fps = f.parse()?;
    }
    if has(args, "--hevc") {
        opts.codec = VideoCodec::Hevc;
    }
    let start = Instant::now();
    let mut last = -1i32;
    run_export(&dir, &project, &opts, |p| {
        let pct = (p * 100.0) as i32;
        if pct / 10 != last / 10 {
            eprintln!("  {pct}%");
            last = pct;
        }
        true
    })?;
    eprintln!("exported {} in {:.1}s", out.display(), start.elapsed().as_secs_f64());
    Ok(())
}

pub fn frame(args: &[String]) -> anyhow::Result<()> {
    let dir = PathBuf::from(args.first().context("usage: frame PROJECT_DIR --time T --out PNG")?);
    let mut project = Project::load(&dir)?;
    let t: f64 = flag(args, "--time").unwrap_or("0").parse()?;
    let height: u32 = flag(args, "--height").unwrap_or("720").parse()?;
    let out = PathBuf::from(flag(args, "--out").context("--out required")?);
    if let Some(i) = flag(args, "--wallpaper") {
        project.style.background = easydemo_core::Background::Wallpaper { index: i.parse()? };
    }
    if has(args, "--no-zoom") {
        project.timeline.zooms.clear();
    }
    render_png(&dir, &project, t, height, &out)?;
    eprintln!("wrote {}", out.display());
    Ok(())
}

pub fn synth(args: &[String]) -> anyhow::Result<()> {
    let dir = PathBuf::from(args.first().context("usage: synth DIR [--seconds N] [--audio]")?);
    let secs: f64 = flag(args, "--seconds").unwrap_or("8").parse()?;
    let p = easydemo_engine::synth::make_synthetic_project_with(&dir, secs, has(args, "--audio"), has(args, "--camera"))?;
    eprintln!("synthetic project at {} ({} zooms)", dir.display(), p.timeline.zooms.len());
    Ok(())
}
