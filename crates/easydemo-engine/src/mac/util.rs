//! Small helpers around objc2 / CoreMedia.

use std::path::Path;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_media::{CMClock, CMTime, CMTimeFlags};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

pub fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

pub fn file_url(path: &Path) -> Retained<NSURL> {
    let s = NSString::from_str(&path.to_string_lossy());
    NSURL::fileURLWithPath(&s)
}

pub fn num_i(v: i64) -> Retained<NSNumber> {
    NSNumber::new_i64(v)
}

pub fn num_f(v: f64) -> Retained<NSNumber> {
    NSNumber::new_f64(v)
}

pub fn num_b(v: bool) -> Retained<NSNumber> {
    NSNumber::new_bool(v)
}

/// Build an `NSDictionary<NSString, AnyObject>` from (key, value) pairs.
pub fn dict(pairs: &[(&NSString, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<&NSString> = pairs.iter().map(|p| p.0).collect();
    let vals: Vec<&AnyObject> = pairs.iter().map(|p| p.1).collect();
    NSDictionary::from_slices(&keys, &vals)
}

pub fn cmtime_seconds(seconds: f64) -> CMTime {
    unsafe { CMTime::with_seconds(seconds, 600_000) }
}

pub fn cmtime_to_seconds(t: CMTime) -> f64 {
    if !t.flags.contains(CMTimeFlags::Valid) || t.timescale == 0 {
        return f64::NAN;
    }
    t.value as f64 / t.timescale as f64
}

/// Current host time in seconds (same clock ScreenCaptureKit stamps samples with).
pub fn host_seconds() -> f64 {
    unsafe {
        let clock = CMClock::host_time_clock();
        cmtime_to_seconds(clock.time())
    }
}

pub fn ns_error_string(err: &objc2_foundation::NSError) -> String {
    err.localizedDescription().to_string()
}

/// Keeps the Mac and its display awake, and this app at full speed, until dropped.
pub struct KeepAwake(Retained<objc2::runtime::ProtocolObject<dyn objc2::runtime::NSObjectProtocol>>);

unsafe impl Send for KeepAwake {}

impl KeepAwake {
    pub fn new(reason: &str, display: bool) -> Self {
        use objc2_foundation::{NSActivityOptions, NSProcessInfo};
        let mut o = NSActivityOptions::UserInitiated;
        if display {
            o |= NSActivityOptions::IdleDisplaySleepDisabled;
        }
        Self(NSProcessInfo::processInfo().beginActivityWithOptions_reason(o, &ns(reason)))
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        unsafe { objc2_foundation::NSProcessInfo::processInfo().endActivity(&self.0) };
    }
}

/// Run `f` and free the temporary system objects it made right away.
pub fn pooled<T>(f: impl FnOnce() -> T) -> T {
    objc2::rc::autoreleasepool(|_| f())
}
