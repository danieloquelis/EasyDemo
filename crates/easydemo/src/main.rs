mod cli;
mod cli_export;
mod editor;
mod icons;
mod library;
mod menubar;
mod platform;
mod presets;
mod recorder_ui;
mod settings;
mod state;
mod testpattern;
mod text_input;
mod theme;
mod widgets;

use gpui::BorrowAppContext;
use std::time::Duration;

use gpui::{App, KeyBinding, Menu, MenuItem, actions};

use crate::state::{AppState, Mode, PopoverKind};

actions!(easydemo, [Quit, NewRecording, About, Acknowledgements, Hide, HideOthers, ShowSettings, ShowInDock, OpenProject, OpenLast]);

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
    let app = gpui_platform::application().with_assets(icons::Assets);
    // Clicking the Dock icon brings the record bar back.
    app.on_reopen(|cx| {
        if cx.global::<AppState>().recording.is_none() {
            recorder_ui::open_bar(cx);
        }
    });
    app.on_open_urls(menubar::open_urls);
    app.run(|cx: &mut App| {
        cx.set_global(AppState::new());
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &NewRecording, cx| {
            if cx.global::<AppState>().recording.is_none() {
                menubar::run(menubar::Command::New, cx);
            }
        });
        cx.on_action(|_: &ShowSettings, cx| menubar::run(menubar::Command::Settings, cx));
        cx.on_action(|_: &ShowInDock, cx| menubar::run(menubar::Command::ShowInDock, cx));
        cx.on_action(|_: &OpenProject, cx| menubar::run(menubar::Command::Open, cx));
        cx.on_action(|_: &OpenLast, cx| menubar::run(menubar::Command::OpenLast, cx));
        cx.on_action(|_: &About, _| platform::show_about());
        cx.on_action(|_: &Acknowledgements, _| platform::show_acknowledgements());
        cx.on_action(|_: &Hide, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-n", NewRecording, None),
            KeyBinding::new("cmd-,", ShowSettings, None),
            KeyBinding::new("cmd-d", ShowInDock, None),
            KeyBinding::new("cmd-o", OpenProject, None),
            KeyBinding::new("alt-cmd-z", OpenLast, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
        ]);
        cx.set_menus([Menu {
            name: "EasyDemo".into(),
            items: vec![
                MenuItem::action("About EasyDemo", About),
                MenuItem::action("Acknowledgements", Acknowledgements),
                MenuItem::separator(),
                MenuItem::action("Settings…", ShowSettings),
                MenuItem::separator(),
                MenuItem::action("New Recording", NewRecording),
                MenuItem::action("Open Project…", OpenProject),
                MenuItem::action("Open Last Project", OpenLast),
                MenuItem::separator(),
                MenuItem::action("Hide EasyDemo", Hide),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::separator(),
                MenuItem::action("Quit EasyDemo", Quit),
            ],
            disabled: false,
        }]);
        cx.on_app_quit(|cx| {
            recorder_ui::finish_recording_on_quit(cx);
            cx.global::<state::AppState>().settings.save();
            async {}
        })
        .detach();
        menubar::install(cx);
        if !platform::is_self_test() {
            menubar::install_hot_keys();
        }
        if !cx.global::<AppState>().settings.show_in_dock {
            platform::set_dock_icon_visible(false);
        }
        let scene = std::env::var("EASYDEMO_SCENE").ok();
        match scene.as_deref() {
            Some(s) if s.starts_with("editor:") => {
                let first = s.split(';').next().unwrap_or(s);
                editor::open_editor(first.trim_start_matches("editor:").into(), cx)
            }
            // Started by opening a project in Finder.
            None if menubar::open_waiting(cx) => {}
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
                    "library" => recorder_ui::debug_open_popover(PopoverKind::Library, pb * 0.72, cx),
                    "countdown" => cx.update_global::<AppState, _>(|s, _| {
                        s.settings.countdown = 3;
                        s.settings.hide_dock_icon = true;
                    }),
                    "close-editor" => {
                        if let Some(h) = editor::debug_window() {
                            recorder_ui::close_window(h, cx);
                        }
                    }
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
                    p if p.starts_with("key:") => debug_keys(&p[4..], cx),
                    p if p.starts_with("scroll:") => debug_scroll(&p[7..], cx),
                    p if p.starts_with("mouse:") => debug_mouse(&p[6..], 1, cx),
                    p if p.starts_with("double:") => debug_mouse(&p[7..], 2, cx),
                    p if p.starts_with("snap:") => {
                        if let Ok(dir) = std::env::var("EASYDEMO_SNAPSHOT") {
                            let name = p[5..].to_string();
                            cx.background_executor()
                                .spawn(async move {
                                    let r = easydemo_engine::content::snapshot_own_windows(std::path::Path::new(&dir), &name);
                                    println!("snap {name}: {} windows", r.map(|v| v.len()).unwrap_or(0));
                                })
                                .detach();
                        }
                    }
                    p if p.starts_with("ed.") => editor::debug_action(&p[3..], cx),
                    // Pretend devices: self-tests never switch on the real ones.
                    "devices" => cx.update_global::<AppState, _>(|s, _| {
                        s.settings.camera = Some(recorder_ui::TEST_DEVICE.into());
                        s.settings.mic = Some(recorder_ui::TEST_DEVICE.into());
                    }),
                    "hot-keys" => menubar::install_hot_keys(),
                    p if p.starts_with("menubar:") => menubar::debug(&p[8..], cx),
                    "permissions" => recorder_ui::debug_permissions(cx),
                    "about" => platform::show_about(),
                    "acknowledgements" => platform::show_acknowledgements(),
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
            .spawn(async move {
                anyhow::ensure!(platform::screen_access_granted(), "no screen recording permission");
                easydemo_engine::content::snapshot_own_windows(std::path::Path::new(&dir2), "win")
            })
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

/// Types into the editor window: `key:cmd-a` for one key, `key:text=Hello` for letters.
fn debug_keys(spec: &str, cx: &mut App) {
    let Some(h) = editor::debug_window() else { return };
    let spec = spec.to_string();
    let _ = h.update(cx, |_, window, cx| {
        let key = |key: &str, char: Option<String>, platform| gpui::Keystroke {
            key: key.into(),
            key_char: char,
            modifiers: gpui::Modifiers { platform, ..Default::default() },
            ..Default::default()
        };
        let keys = match spec.strip_prefix("text=") {
            Some(t) => t.chars().map(|c| key(if c == ' ' { "space" } else { "a" }, Some(c.to_string()), false)).collect(),
            None => match spec.strip_prefix("cmd-") {
                Some(k) => vec![key(k, None, true)],
                None => vec![key(&spec, None, false)],
            },
        };
        for k in keys {
            window.dispatch_keystroke(k, cx);
        }
    });
}

/// `X:Y:DY` scrolls inside the editor window, for self-tests.
fn debug_scroll(spec: &str, cx: &mut App) {
    let n: Vec<f32> = spec.split(':').filter_map(|v| v.parse().ok()).collect();
    let (&[x, y, dy], Some(h)) = (n.as_slice(), editor::debug_window()) else { return };
    let _ = h.update(cx, |_, window, cx| {
        let ev = gpui::ScrollEvent {
            position: gpui::point(gpui::px(x), gpui::px(y)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(dy))),
            ..Default::default()
        };
        window.dispatch_event(gpui::PlatformInput::Scroll(ev), cx);
    });
}

/// `WINDOW:X:Y` clicks, `WINDOW:X:Y:X2:Y2` drags. Events go straight to our own window, so the
/// real pointer never moves.
fn debug_mouse(spec: &str, clicks: usize, cx: &mut App) {
    use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point, px};
    let mut it = spec.split(':');
    let name = it.next().unwrap_or("").to_string();
    let n: Vec<f32> = it.filter_map(|v| v.parse().ok()).collect();
    if n.len() < 2 {
        return;
    }
    let a = point(px(n[0]), px(n[1]));
    let b = if n.len() >= 4 { point(px(n[2]), px(n[3])) } else { a };
    let mv = |p, pressed| {
        PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: pressed, modifiers: Modifiers::default() })
    };
    let left = MouseButton::Left;
    let mut events = vec![
        mv(a, None),
        PlatformInput::MouseDown(MouseDownEvent {
            button: left,
            position: a,
            modifiers: Modifiers::default(),
            click_count: clicks,
            first_mouse: false,
        }),
    ];
    if a != b {
        for i in 1..=8 {
            let f = i as f32 / 8.0;
            events.push(mv(point(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f), Some(left)));
        }
    }
    events.push(PlatformInput::MouseUp(MouseUpEvent {
        button: left,
        position: b,
        modifiers: Modifiers::default(),
        click_count: clicks,
    }));
    let then_close = std::env::var_os("EASYDEMO_CLOSE_AFTER_MOUSE").is_some();
    cx.spawn(async move |cx| {
        for ev in events {
            let ok = cx.update(|cx| {
                let h = if name == "editor" { editor::debug_window() } else { recorder_ui::debug_window(&name, cx) };
                match h {
                    Some(h) => h
                        .update(cx, |_, window, cx| {
                            let before = window.mouse_position();
                            let kind = format!("{ev:?}").chars().take(9).collect::<String>();
                            window.dispatch_event(ev, cx);
                            log::debug!("mouse {name} {kind} pointer was {before:?}");
                        })
                        .is_ok(),
                    None => false,
                }
            });
            if !ok {
                log::error!("mouse step: window `{name}` is gone");
                break;
            }
            // Let the UI redraw between events, as it would with a real mouse.
            cx.background_executor().timer(Duration::from_millis(40)).await;
        }
        if then_close {
            cx.update(|cx| {
                if let Some(h) = editor::debug_window() {
                    recorder_ui::close_window(h, cx);
                }
            });
        }
    })
    .detach();
}
