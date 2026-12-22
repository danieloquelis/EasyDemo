# EasyDemo - Screen Recorder
[![Release](https://img.shields.io/github/v/release/danieloquelis/EasyDemo?label=Release&color=3380ff)](https://github.com/danieloquelis/EasyDemo/releases/latest)
[![macOS](https://img.shields.io/github/actions/workflow/status/danieloquelis/EasyDemo/macos.yml?branch=main&event=push&label=macOS&logo=apple&logoColor=white)](https://github.com/danieloquelis/EasyDemo/actions/workflows/macos.yml)
[![Windows](https://img.shields.io/github/actions/workflow/status/danieloquelis/EasyDemo/windows.yml?branch=main&event=push&label=Windows&logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA4OCA4OCI+PHBhdGggZmlsbD0id2hpdGUiIGQ9Ik0wIDEyLjQgMzUuNyA3LjV2MzQuNUgwem00MC01LjZMODcuMyAwdjQxLjZINDB6TTAgNDUuN2gzNS43djM0LjZMMCA3NS40em00MCAuNWg0Ny4zVjg4TDQwIDgxLjN6Ii8+PC9zdmc+)](https://github.com/danieloquelis/EasyDemo/actions/workflows/windows.yml)
[![License: MIT](https://img.shields.io/github/license/danieloquelis/EasyDemo?label=License&color=e8892b)](LICENSE)
[![App Store](https://img.shields.io/badge/App%20Store-Download-3380ff?logo=apple&logoColor=white)](https://apps.apple.com/de/app/easydemo-screen-recorder/id6754762371?l=en-GB)
[![Windows download](https://img.shields.io/badge/Windows-Download-3380ff?logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA4OCA4OCI+PHBhdGggZmlsbD0id2hpdGUiIGQ9Ik0wIDEyLjQgMzUuNyA3LjV2MzQuNUgwem00MC01LjZMODcuMyAwdjQxLjZINDB6TTAgNDUuN2gzNS43djM0LjZMMCA3NS40em00MCAuNWg0Ny4zVjg4TDQwIDgxLjN6Ii8+PC9zdmc+)](https://github.com/danieloquelis/EasyDemo/releases/latest)

Beautiful screen recordings for macOS and Windows. A free and open-source alternative to Screen Studio, built in Rust
and GPUI. Professional-quality recordings shouldn't be behind a paywall.

![The EasyDemo editor](assets/screenshots/editor.png)

| Record | Zoom on clicks | Captions |
| --- | --- | --- |
| ![The record bar and the menu bar menu](assets/screenshots/record.png) | ![A zoom that follows a click](assets/screenshots/zoom.png) | ![Captions made from speech](assets/screenshots/captions.png) |

## Description

**EasyDemo** turns a quick screen recording into a polished demo: automatic zooms, smooth pointer movement, styled
backgrounds, a camera overlay and captions. It is completely free: no account, no subscription, no watermark.

Born from the frustration of screen recorders being locked behind paywalls, EasyDemo gives creators, developers and
everyone a styled and quick way to record their screen without subscription fees or usage limits.

The app is **offline-first**: everything is processed on your computer with the system's own frameworks
(ScreenCaptureKit, AVFoundation and Metal on macOS; Windows.Graphics.Capture, Media Foundation and Direct3D on Windows).
No data leaves your device.

## Download

- **macOS:** [Mac App Store](https://apps.apple.com/de/app/easydemo-screen-recorder/id6754762371?l=en-GB&mt=12)
- **Windows:** `EasyDemo-<version>-Setup.exe` from the [latest release](https://github.com/danieloquelis/EasyDemo/releases/latest),
  or the Microsoft Store (coming soon). The Setup file isn't signed yet, so Windows asks once whether to run it
  ("More info", then "Run anyway"). It installs for you only, without administrator rights.

[![Download on the App Store](https://developer.apple.com/assets/elements/badges/download-on-the-app-store.svg)](https://apps.apple.com/de/app/easydemo-screen-recorder/id6754762371?l=en-GB&mt=12)
[![Download for Windows](assets/badges/download-for-windows.svg)](https://github.com/danieloquelis/EasyDemo/releases/latest)

### Core Principles

- **Offline-first:** All processing happens locally—no cloud, no account, no analytics
- **Fast:** Written in Rust, drawn and exported on the graphics chip
- **Professional Output:** Exported videos are high-quality and polished
- **Simplicity:** Record → adjust → export

## Features

- **Recording:** a display, a window or an area, with system sound, microphone and camera, which you can check before you start
- **Automatic zooms:** follow your clicks, and can be moved, added or removed on the timeline
- **Pointer:** smoothed, resizable, always sharp, with a click effect
- **Camera:** drag it anywhere, or use split screen, a cutout without your background, or full screen, and change it over time
- **Captions:** made on your computer from what you say, with words you can correct
- **Style:** wallpapers, gradients, colors or your own picture, padding, rounded corners, shadow and saved presets
- **Editing:** cut, trim, change speed, crop, undo
- **Export:** MP4 up to 4K at 60 fps, H.264 or HEVC, wide, vertical or square
- **Always at hand:** start, stop and open recordings from the menu bar (macOS) or the icon beside the clock (Windows),
  also with shortcuts from any app

## System Requirements

- **macOS** 15 or later, on Apple silicon or Intel. Screen Recording permission; camera, microphone and speech
  recognition only if you use them
- **Windows** 11, 64-bit (x64). Captions download a speech model (about 190 MB, Whisper) the first time you make them

## Building

```bash
cargo run -p easydemo                # run the app (macOS or Windows)
cargo test --workspace               # tests
scripts/bundle.sh                    # macOS: target/release/EasyDemo.app
scripts/bundle.sh --sandbox          # macOS: the same with the App Store sandbox
./scripts/package-windows.ps1        # Windows: the Setup file and the Store package in target\dist
```

On Windows you need the Visual Studio Build Tools (C++), the Windows SDK and LLVM, with `LIBCLANG_PATH` pointing to
LLVM's `bin` folder.

## Privacy & Security

All recording and processing happens **locally** on your computer. No data is uploaded to any cloud service or
external server. Recordings are saved to your Movies folder on macOS and your Videos folder on Windows. See the
[privacy policy](PRIVACY.md).

---

Built with Rust, [GPUI](https://www.gpui.rs) and each system's native frameworks.
