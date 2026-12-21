mod cli;
mod cli_export;
mod editor;
mod icons;
mod library;
mod platform;
mod recorder_ui;
mod settings;
mod state;
mod testpattern;
mod theme;
mod widgets;

use gpui::BorrowAppContext;
use std::time::Duration;

use gpui::App;

use crate::state::{AppState, Mode, PopoverKind};

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() && !args[0].starts_with("-psn") {
        if let Err(e) = cli::run(args) {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    run_app();
}

fn run_app() {
    gpui_platform::application().with_assets(icons::Assets).run(|cx: &mut App| {
        cx.set_global(AppState::new());
        let scene = std::env::var("EASYDEMO_SCENE").ok();
        match scene.as_deref() {
            Some(s) if s.starts_with("editor:") => {
                let first = s.split(';').next().unwrap_or(s);
                editor::open_editor(first.trim_start_matches("editor:").into(), cx)
            }
            _ => {
                recorder_ui::open_bar(cx);
                if scene.is_none() {
                    recorder_ui::check_screen_permission(cx);
                }
            }
        }
        cx.activate(true);
        if let Some(scene) = scene {
            apply_scene(&scene, cx);
        }
        if let Ok(dir) = std::env::var("EASYDEMO_SNAPSHOT") {
            schedule_snapshot(dir, cx);
        }
    });
}

/// Debug scenes for automated screenshots (EASYDEMO_SCENE=...).
fn apply_scene(scene: &str, cx: &mut App) {
    // Steps separated by ';' run 1.2 s apart; parts separated by ',' run together.
    for (i, step) in scene.split(';').enumerate() {
        apply_step(step.to_string(), 500 + 1200 * i as u64, cx);
    }
}

fn apply_step(scene: String, delay_ms: u64, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(delay_ms)).await;
        let _ = cx.update(|cx| {
            let pb = cx.primary_display().map(|d| d.bounds().size.width).unwrap_or(gpui::px(1500.));
            for part in scene.split(',') {
                match part {
                    "settings" => recorder_ui::debug_open_popover(PopoverKind::Settings, pb * 0.75, cx),
                    "mic" => recorder_ui::debug_open_popover(PopoverKind::Mic, pb * 0.5, cx),
                    "sound" => recorder_ui::debug_open_popover(PopoverKind::Sound, pb * 0.62, cx),
                    "camera" => recorder_ui::debug_open_popover(PopoverKind::Camera, pb * 0.4, cx),
                    "display" => recorder_ui::debug_select_mode(Mode::Display, cx),
                    "window" => recorder_ui::debug_select_mode(Mode::Window, cx),
                    "area" => recorder_ui::debug_select_mode(Mode::Area, cx),
                    "sound-apps" => cx.update_global::<AppState, _>(|s, _| s.settings.system_audio_all = false),
                    "area-demo" => cx.update_global::<AppState, _>(|s, _| {
                        if let Some(id) = s.main_display_id() {
                            s.selection = state::Selection::Area { display_id: id, x: 300.0, y: 200.0, w: 800.0, h: 450.0 };
                        }
                    }),
                    "start" => recorder_ui::start_recording(cx),
                    "stop" => recorder_ui::stop_recording(cx),
                    "spawn-testpattern" => {
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = std::process::Command::new(exe).args(["testpattern", "--seconds", "40"]).spawn();
                        }
                    }
                    // Test-friendly settings: no countdown, no audio/camera, nothing persisted.
                    "quiet" => cx.update_global::<AppState, _>(|s, _| {
                        s.settings.countdown = 0;
                        s.settings.system_audio = false;
                        s.settings.mic = None;
                        s.settings.camera = None;
                        s.settings.hide_dock_icon = false;
                        s.settings.open_editor_after = true;
                    }),
                    "select-testpattern" => {
                        cx.update_global::<AppState, _>(|s, _| {
                            s.refresh();
                            if let Some(w) = s.content.windows.iter().find(|w| w.title.contains(testpattern::TITLE)).cloned() {
                                s.mode = Some(Mode::Window);
                                s.selection = state::Selection::Window(w);
                            } else {
                                log::error!("test pattern window not found");
                            }
                        });
                    }
                    p if p.starts_with("ed.") => editor::debug_action(&p[3..], cx),
                    "notice" => recorder_ui::debug_notice(cx),
                    "hud" => recorder_ui::debug_open_hud(cx),
                    _ => {}
                }
            }
        });
    })
    .detach();
}

fn schedule_snapshot(dir: String, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(std::env::var("EASYDEMO_SNAPSHOT_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(2500))).await;
        let dir2 = dir.clone();
        let res = cx
            .background_executor()
            .spawn(async move { easydemo_engine::content::snapshot_own_windows(std::path::Path::new(&dir2), "win") })
            .await;
        match res {
            Ok(paths) => {
                for p in paths {
                    println!("snapshot {}", p.display());
                }
            }
            Err(e) => eprintln!("snapshot failed: {e:#}"),
        }
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}
