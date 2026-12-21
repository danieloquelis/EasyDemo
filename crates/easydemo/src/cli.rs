//! Headless command line interface (used for scripting and self-tests).
//!
//! ```text
//! easydemo list
//! easydemo record [--display ID | --window ID | --area X,Y,W,H] [--seconds N] [--mic ID|default]
//!                 [--system-audio] [--fps N] [--out DIR]
//! easydemo export PROJECT_DIR [--out FILE] [--height N] [--hevc]
//! easydemo frame PROJECT_DIR --time T --out PNG [--height N]
//! ```

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, bail};
use easydemo_engine::capture::{CaptureTarget, RecordOptions, Recorder, SystemAudio};
use easydemo_engine::content;

pub fn run(args: Vec<String>) -> anyhow::Result<()> {
    let cmd = args.first().map(String::as_str).unwrap_or("");
    let rest = &args[1.min(args.len())..];
    match cmd {
        "list" => list(),
        "record" => record(rest),
        "export" => crate::cli_export::export(rest),
        "frame" => crate::cli_export::frame(rest),
        "synth" => crate::cli_export::synth(rest),
        "permissions" => {
            use easydemo_engine::camera::{camera_permission, microphone_permission};
            println!("screen: {}", crate::platform::screen_access_granted());
            println!("camera: {:?}", camera_permission());
            println!("microphone: {:?}", microphone_permission());
            // Prepared but not switched on.
            use easydemo_engine::preview::{CameraPreview, MicMeter};
            for c in easydemo_engine::camera::list_cameras() {
                println!("{}: {}", c.name, CameraPreview::new(&c.id).map_or_else(|e| format!("{e:#}"), |_| "ready".into()));
            }
            for m in easydemo_engine::content::list_microphones() {
                println!("{}: {}", m.name, MicMeter::new(&m.id).map_or_else(|e| format!("{e:#}"), |_| "ready".into()));
            }
            Ok(())
        }
        // Needs the app bundle: open -n -W EasyDemo.app --args transcribe DIR [LANG]
        "transcribe" => {
            use easydemo_engine::transcribe as t;
            let dir = rest.first().ok_or_else(|| anyhow::anyhow!("transcribe DIR [LANG]"))?;
            println!("languages: {:?}", t::languages());
            anyhow::ensure!(t::request_permission(), "no permission for speech recognition");
            let lang = rest.get(1).cloned().or_else(|| t::default_language(&t::languages())).unwrap_or_default();
            let words = t::transcribe(&easydemo_core::ProjectPaths::new(dir), &lang, |_| true)?;
            println!("{lang}: {}", serde_json::to_string(&words)?);
            Ok(())
        }
        // Where the presenter's face is in a project's camera video, a few times a second.
        "faces" => {
            let dir = rest.first().ok_or_else(|| anyhow::anyhow!("faces DIR"))?;
            let camera = easydemo_core::ProjectPaths::new(dir).camera();
            let started = std::time::Instant::now();
            let track = easydemo_engine::vision::FaceTrack::load_or_analyze(&camera)?;
            println!("analysed in {:.1}s, faces found: {}", started.elapsed().as_secs_f64(), !track.is_empty());
            for t in [0.5, 1.5, 2.5, 3.5, 4.5] {
                println!("{t}s: {:?}", track.at(t));
            }
            Ok(())
        }
        "testpattern" => {
            crate::testpattern::run(flag(rest, "--seconds").unwrap_or("30").parse().unwrap_or(30.0), flag(rest, "--log").map(Into::into));
            Ok(())
        }
        _ => bail!("unknown command `{cmd}` (try: list, record, export, frame)"),
    }
}

pub fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

pub fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn list() -> anyhow::Result<()> {
    let c = content::list_content()?;
    println!("Displays:");
    for d in &c.displays {
        println!("  {} {:?} {}", d.id, d.frame, d.name);
    }
    println!("Windows:");
    for w in &c.windows {
        println!("  {} [{}] {:?} {}", w.id, w.app, w.frame, w.title);
    }
    println!("Apps:");
    for a in &c.apps {
        println!("  {} {} ({})", a.pid, a.name, a.bundle_id);
    }
    println!("Microphones:");
    for m in content::list_microphones() {
        println!("  {} {}{}", m.id, m.name, if m.is_default { " (default)" } else { "" });
    }
    println!("Cameras:");
    for c in easydemo_engine::camera::list_cameras() {
        println!("  {} {}", c.id, c.name);
    }
    Ok(())
}

fn record(args: &[String]) -> anyhow::Result<()> {
    let c = content::list_content()?;
    let target = if let Some(id) = flag(args, "--window") {
        CaptureTarget::Window { window_id: id.parse()? }
    } else if let Some(a) = flag(args, "--area") {
        let v: Vec<f64> = a.split(',').map(|s| s.trim().parse()).collect::<Result<_, _>>()?;
        if v.len() != 4 {
            bail!("--area expects X,Y,W,H");
        }
        let d = c.displays.first().context("no display")?;
        CaptureTarget::Area { display_id: d.id, x: v[0], y: v[1], width: v[2], height: v[3] }
    } else {
        let id = match flag(args, "--display") {
            Some(id) => id.parse()?,
            None => c.displays.first().context("no display")?.id,
        };
        CaptureTarget::Display { display_id: id }
    };
    let seconds: f64 = flag(args, "--seconds").map(str::parse).transpose()?.unwrap_or(3.0);
    let fps: u32 = flag(args, "--fps").map(str::parse).transpose()?.unwrap_or(60);
    let out = flag(args, "--out").map(PathBuf::from).unwrap_or_else(|| {
        crate::platform::default_library_dir().join(format!("CLI Recording {}.easydemo", timestamp()))
    });
    let system_audio = if has(args, "--system-audio") { SystemAudio::All } else { SystemAudio::Off };
    let opts = RecordOptions {
        target,
        system_audio,
        mic: flag(args, "--mic").map(String::from),
        camera: flag(args, "--camera").map(String::from),
        fps,
        hide_desktop_icons: has(args, "--hide-desktop-icons"),
        project_dir: out.clone(),
    };
    eprintln!("recording {seconds}s → {}", out.display());
    let rec = Recorder::start(opts)?;
    std::thread::sleep(Duration::from_secs_f64(seconds));
    eprintln!("frames captured: {}", rec.frames());
    let project = rec.stop()?;
    println!("{}", serde_json::to_string_pretty(&project.recording)?);
    println!("zooms: {}", project.timeline.zooms.len());
    Ok(())
}

pub fn timestamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{secs}")
}
