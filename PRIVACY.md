# Privacy Policy for EasyDemo

**Last Updated: December 22, 2026**

## Introduction

EasyDemo ("we", "our", or "the app") is committed to protecting your privacy. This Privacy Policy explains how EasyDemo
handles your information when you use our screen recording application on macOS and Windows.

## Our Privacy Commitment

**EasyDemo is designed with privacy as a core principle.** The app works offline and does not collect, transmit, or
share any personal data with us or with third parties. There is no account, no analytics and no upload.

## Information We Do NOT Collect

EasyDemo does **NOT** collect, store, or transmit:

- Personal identification information
- Usage analytics or telemetry data
- Crash reports or diagnostic data
- Device identifiers or hardware information
- Network activity or browsing history
- Location data
- Any information about your recordings or their content

## Information Stored Locally

EasyDemo stores the following information **locally on your device only**:

### Application Preferences
- Your recording settings, saved presets and the background pictures you choose, in the app's own folder (on Windows,
  `AppData\Roaming\EasyDemo`)

### Recording Files
- Recordings are saved to your Movies folder on macOS (`~/Movies/EasyDemo/`) and your Videos folder on Windows
  (`Videos\EasyDemo`): the screen, the pointer's positions and clicks, and the sound and camera when you turn them on
- Captions and face positions, when you use those features, are saved with the recording
- All recording data remains on your device and is never transmitted elsewhere
- You have full control over these files and can delete them at any time

## Permissions Required

### Screen Recording
- **Purpose**: To capture the display, window or area you choose to record
- **Usage**: Only active during recording sessions
- **macOS**: You can revoke this permission at any time in System Settings > Privacy & Security > Screen Recording
- **Windows**: Windows shows a border around what is being recorded. The Microsoft Store version may ask once whether
  EasyDemo can record without that border; you can change the answer in Settings > Privacy & security

### Camera Access
- **Purpose**: To add an optional camera overlay to your recordings
- **Usage**: Only when you enable the camera
- **Before recording**: While a camera is chosen and the record bar is open, you see its live picture, so the camera
  is on. None of this is saved
- **Control**: System Settings > Privacy & Security > Camera on macOS; Settings > Privacy & security > Camera on Windows

### Microphone Access
- **Purpose**: To record your voice alongside your screen recordings
- **Usage**: Only when you enable the microphone
- **Before recording**: While a microphone is chosen and the record bar is open, you see how loud it is, so the
  microphone is on. None of this is saved
- **Control**: System Settings > Privacy & Security > Microphone on macOS; Settings > Privacy & security > Microphone
  on Windows

### Speech Recognition (macOS)
- **Purpose**: To turn what you say in a recording into captions
- **Usage**: Only when you click "Make captions". Recognition runs on your Mac; nothing is sent to Apple or anyone else
- **Control**: You can revoke this permission at any time in System Settings > Privacy & Security > Speech Recognition

## Data Processing

All video and audio processing occurs **entirely on your device**, with each system's own tools.

**On macOS:**
- ScreenCaptureKit for screen capture
- AVFoundation for the camera, sound and video encoding
- Metal for visual effects
- Vision for face tracking and background removal
- Speech for captions, limited to on-device recognition

**On Windows:**
- Windows.Graphics.Capture and WASAPI for the screen and sound
- Media Foundation for the camera, sound and video encoding
- Direct3D for visual effects
- Windows' face detector and Windows machine learning for face tracking and background removal
- Whisper, an open speech model, for captions

No data is sent to external servers or cloud services.

## The One Download (Windows)

On Windows, the first time you click "Make captions", EasyDemo downloads a speech model (about 190 MB, OpenAI's
Whisper) from Hugging Face. This is the only time the app goes online. Only the request for that file is sent; nothing
about you or your recordings is. After that, captions are made on your PC without the internet. If you never make
captions, EasyDemo never goes online.

## Third-Party Services

EasyDemo does **NOT** use any third-party services, including:
- Analytics platforms
- Crash reporting tools
- Advertising networks
- Cloud storage providers
- Social media integrations

## Data Retention

- Application preferences remain on your device until you uninstall the app
- Recording files remain in your Movies or Videos folder until you delete them
- Uninstalling EasyDemo removes its preferences (and on Windows the speech model) but does not delete your recordings

## Children's Privacy

EasyDemo does not knowingly collect any information from anyone, including children under the age of 13. The app is
designed to be safe for users of all ages.

## Changes to This Privacy Policy

We may update this Privacy Policy from time to time to reflect changes in the app or legal requirements. Any changes
will be posted in this document with an updated "Last Updated" date.

## Data Security

Your recordings and preferences are stored with your system's standard protections:
- Files are protected by your user account's permissions
- Data never leaves your device
- No encryption keys or passwords are stored by the app

## Your Rights and Control

You have complete control over your data:
- **Access**: All data is stored in standard folders you can open
- **Deletion**: Uninstall the app to remove preferences, or delete recording files yourself
- **Portability**: Recordings are folders with standard video, sound and .json files, exports are standard .mp4 files,
  and they can be moved or copied freely
- **Permission Control**: Revoke any permission in your system's settings at any time

## Compliance

EasyDemo is designed to comply with:
- Apple's App Store Review Guidelines and macOS privacy best practices
- Microsoft Store Policies and Windows privacy best practices
- General Data Protection Regulation (GDPR) principles
- California Consumer Privacy Act (CCPA) principles

Since the app does not collect personal data, most data protection regulations do not apply to EasyDemo's operation.

## Contact Information

For questions about this Privacy Policy or EasyDemo's privacy practices, please contact:

**Developer**: Daniel Oquelis
**Email**: daniel.oquelis@gmail.com
**Copyright**: © 2025–2026 Daniel Oquelis

## Transparency

EasyDemo is built with the following privacy-first principles:

1. **Offline-First**: No internet connection required; on Windows only the one optional caption download
2. **Local Processing**: All computation happens on your device
3. **No Tracking**: Zero analytics, telemetry, or user tracking
4. **Minimal Data**: Only essential preferences stored locally
5. **User Control**: You control all recordings and can delete them anytime
6. **Open About Permissions**: Clear explanation of why each permission is needed

## Store Privacy Labels

**App Store:** EasyDemo declares "Data Not Collected". It falls under Apple's "No Data Collected" category.

**Microsoft Store:** EasyDemo can use your camera and microphone, so its listing links to this policy, but it collects
no data.

---

**Summary**: EasyDemo respects your privacy by not collecting any personal data, working offline, and giving you full
control over your recordings. All data stays on your device, always.
