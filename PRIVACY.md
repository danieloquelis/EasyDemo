# Privacy Policy for EasyDemo

**Last Updated: December 21, 2026**

## Introduction

EasyDemo ("we", "our", or "the app") is committed to protecting your privacy. This Privacy Policy explains how EasyDemo handles your information when you use our macOS screen recording application.

## Our Privacy Commitment

**EasyDemo is designed with privacy as a core principle.** The app operates entirely offline and does not collect, transmit, or share any personal data with third parties.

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
- Your recording settings, saved presets and the background pictures you choose (stored in the app's own folder)

### Recording Files
- Recordings are saved locally to your Movies folder (`~/Movies/EasyDemo/`): the screen, the pointer's positions and clicks, and the sound and camera when you turn them on
- Captions and face positions, when you use those features, are saved with the recording
- All recording data remains on your device and is never transmitted elsewhere
- You have full control over these files and can delete them at any time

## Permissions Required

EasyDemo requires the following macOS permissions to function:

### Screen Recording Permission
- **Purpose**: To capture the selected window or screen area you choose to record
- **Usage**: Only active during recording sessions
- **Control**: You can revoke this permission at any time in System Settings > Privacy & Security > Screen Recording

### Camera Access
- **Purpose**: To add an optional webcam overlay to your recordings
- **Usage**: Only when you enable the webcam overlay feature
- **Before recording**: While a camera is chosen and the record bar is open, you see its live picture, so the camera is on. None of this is saved
- **Control**: You can revoke this permission at any time in System Settings > Privacy & Security > Camera

### Microphone Access
- **Purpose**: To record audio commentary alongside your screen recordings
- **Usage**: Only when you enable audio recording
- **Before recording**: While a microphone is chosen and the record bar is open, you see how loud it is, so the microphone is on. None of this is saved
- **Control**: You can revoke this permission at any time in System Settings > Privacy & Security > Microphone

### Speech Recognition
- **Purpose**: To turn what you say in a recording into captions
- **Usage**: Only when you click "Make captions". Recognition runs on your Mac; nothing is sent to Apple or anyone else
- **Control**: You can revoke this permission at any time in System Settings > Privacy & Security > Speech Recognition

## Data Processing

All video and audio processing occurs **entirely on your device** using Apple's native frameworks:
- ScreenCaptureKit for screen capture
- AVFoundation for the camera, sound and video encoding
- Metal for visual effects
- Vision for face tracking and background removal
- Speech for captions, limited to on-device recognition

No data is sent to external servers or cloud services.

## On Windows

The Windows version works the same way, with Windows' own tools: Windows.Graphics.Capture and WASAPI for the screen
and sound, Media Foundation for the camera and video files, Windows' face detector, and Windows machine learning
for background removal. Recordings are saved to `Videos\EasyDemo`.

The one difference is captions. The first time you click "Make captions", EasyDemo downloads a speech model (about
190 MB, OpenAI's Whisper) from Hugging Face, the only time the app goes online. Only the request for that file is
sent; nothing about you or your recordings is. After that, captions are made on your PC without the internet.

## Third-Party Services

EasyDemo does **NOT** use any third-party services, including:
- Analytics platforms
- Crash reporting tools
- Advertising networks
- Cloud storage providers
- Social media integrations

## Data Retention

- Application preferences remain on your device until you uninstall the app
- Recording files remain in your Movies folder until you manually delete them
- Uninstalling EasyDemo will remove application preferences but will not delete your recording files

## Children's Privacy

EasyDemo does not knowingly collect any information from anyone, including children under the age of 13. The app is designed to be safe for users of all ages.

## Changes to This Privacy Policy

We may update this Privacy Policy from time to time to reflect changes in the app or legal requirements. Any changes will be posted in this document with an updated "Last Updated" date.

## Data Security

Your recordings and preferences are stored using macOS's standard security mechanisms:
- Files are protected by your macOS user account permissions
- Data never leaves your device
- No encryption keys or passwords are stored by the app

## Your Rights and Control

You have complete control over your data:
- **Access**: All data is stored in standard macOS locations you can access
- **Deletion**: Simply delete the app to remove preferences, or delete recording files manually
- **Portability**: Recordings are folders with standard .mov, .m4a and .json files, exports are standard .mp4 files, and they can be moved or copied freely
- **Permission Control**: Revoke any permission through System Settings at any time

## Compliance

EasyDemo is designed to comply with:
- Apple's App Store Review Guidelines
- macOS Privacy Best Practices
- General Data Protection Regulation (GDPR) principles
- California Consumer Privacy Act (CCPA) principles

Since the app does not collect personal data, most data protection regulations do not apply to EasyDemo's operation.

## Contact Information

For questions about this Privacy Policy or EasyDemo's privacy practices, please contact:

**Developer**: Daniel Oquelis
**Email**: daniel.oquelis@gmail.com
**Copyright**: © 2025 Daniel Oquelis

## Transparency

EasyDemo is built with the following privacy-first principles:

1. **Offline-First**: No internet connection required or used
2. **Local Processing**: All computation happens on your device
3. **No Tracking**: Zero analytics, telemetry, or user tracking
4. **Minimal Data**: Only essential preferences stored locally
5. **User Control**: You control all recordings and can delete them anytime
6. **Open About Permissions**: Clear explanation of why each permission is needed

## App Store Privacy Labels

For transparency, EasyDemo declares the following in the App Store:

**Data Not Collected**: EasyDemo does not collect any data from this app.

**Data Types**:
- ✅ None

This means EasyDemo falls under Apple's "No Data Collected" category.

---

**Summary**: EasyDemo respects your privacy by not collecting any personal data, operating entirely offline, and giving you full control over your recordings. All data stays on your device, always.
