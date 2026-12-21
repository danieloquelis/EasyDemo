# EasyDemo - Screen Recorder
![Release](https://badgen.net/github/release/danieloquelis/EasyDemo?label=Release)
![Build Status](https://github.com/danieloquelis/EasyDemo/actions/workflows/build.yml/badge.svg)
[![App Store](https://img.shields.io/badge/App%20Store-Download-blue?logo=apple&logoColor=white)](https://apps.apple.com/de/app/easydemo-screen-recorder/id6754762371?l=en-GB)

A free, open-source screen recorder for macOS. Professional-quality recordings shouldn't be behind a paywall. For those who want a quick styled screen recording.

![The EasyDemo editor](assets/screenshots/editor.png)

| Record | Zoom on clicks | Captions |
| --- | --- | --- |
| ![The record bar and the menu bar menu](assets/screenshots/record.png) | ![A zoom that follows a click](assets/screenshots/zoom.png) | ![Captions made from speech](assets/screenshots/captions.png) |

## Description

**EasyDemo** is a macOS screen recorder, written in Rust, that turns a quick recording into a polished demo: automatic zooms, smooth pointer movement, styled backgrounds, a webcam overlay and captions. It is completely free.

Born from the frustration of screen recorders being locked behind paywalls, EasyDemo provides creators, developers, and everyone a styled and quick way to record their screen without subscription fees or usage limits.

The app is designed with an **offline-first** philosophy—everything is processed locally using Apple frameworks (ScreenCaptureKit, AVFoundation, Metal). No data leaves your device, ensuring complete privacy and security.

You can download it from the AppStore:

[![Download on the App Store](https://developer.apple.com/assets/elements/badges/download-on-the-app-store.svg)](https://apps.apple.com/de/app/easydemo-screen-recorder/id6754762371?l=en-GB&mt=12)

### Core Principles

- **Offline-first:** All processing happens locally—no cloud, no external dependencies
- **Fast:** Written in Rust, drawn and exported on the graphics chip
- **Professional Output:** Exported videos are high-quality and polished
- **Simplicity:** Record → adjust → export

## Features

- **Recording:** a display, a window or an area, with system sound, microphone and camera, which you can check before you start
- **Automatic zooms:** follow your clicks, and can be moved, added or removed on the timeline
- **Pointer:** smoothed, resizable, always sharp, with a click effect
- **Camera:** drag it anywhere, or use split screen, a cutout without your background, or full screen, and change it over time
- **Captions:** made on your Mac from what you say, with words you can correct
- **Style:** wallpapers, gradients, colors or your own picture, padding, rounded corners, shadow and saved presets
- **Editing:** cut, trim, change speed, crop, undo
- **Export:** MP4 up to 4K at 60 fps, H.264 or HEVC, wide, vertical or square
- **Menu bar:** start, stop and open recordings from any app, also with shortcuts

## System Requirements

- macOS 15 or later, on Apple silicon or Intel
- Screen Recording permission; camera, microphone and speech recognition only if you use them

## Building

```bash
scripts/bundle.sh            # target/release/EasyDemo.app
scripts/bundle.sh --sandbox  # the same with the App Store sandbox
cargo test --workspace
```

## Privacy & Security

All recording and processing happens **locally** on your Mac. No data is uploaded to any cloud service or external server. Your recordings are saved directly to your Movies folder with complete privacy.

---

Built with Rust, [GPUI](https://www.gpui.rs) and native Apple frameworks.
