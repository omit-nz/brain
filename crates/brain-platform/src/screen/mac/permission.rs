//! The grants capture needs from macOS: Accessibility, Screen Recording, and Automation of each
//! Chromium browser, for its address. macOS is asked only once the person has said yes to screen
//! context, and saying how a grant stands asks for nothing.

use std::ptr;

use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use objc2_core_services::{
    AECreateDesc, AEDesc, AEDeterminePermissionToAutomateTarget, AEDisposeDesc,
    typeApplicationBundleID, typeWildCard,
};

use crate::dialog::Answer;
use crate::screen::catalogue::mac_chromium_ids;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Accessibility,
    ScreenRecording,
    /// Sending Apple events to the app with this bundle id.
    Automation(&'static str),
}

/// The calls about grants that macOS answers, so a test can answer them.
pub trait Grants {
    /// Whether this process holds Screen Recording; never prompts.
    fn screen_recording(&self) -> bool;
    /// Has macOS ask the person for `permission`.
    fn request(&self, permission: Permission);
}

/// Screen Recording taken back, or never given, in the tray's words and on status's line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lapse {
    pub tray: &'static str,
    pub status: &'static str,
}

/// Asks for every grant capture needs, when the person's answer is yes. macOS shows nothing for
/// a grant it already holds. Blocks while the person answers about a browser.
pub fn ask(answer: Answer, grants: &impl Grants) {
    if answer != Answer::Yes {
        return;
    }
    let browsers = mac_chromium_ids().map(Permission::Automation);
    [Permission::Accessibility, Permission::ScreenRecording]
        .into_iter()
        .chain(browsers)
        .for_each(|permission| grants.request(permission));
}

/// What to say while this process does not hold Screen Recording, which macOS takes back from
/// time to time.
pub fn screen_recording_lapse(grants: &impl Grants) -> Option<Lapse> {
    (!grants.screen_recording()).then_some(Lapse {
        tray: "Screen Recording is not allowed",
        status: "screen context: brain is not allowed Screen Recording in System Settings, \
                 Privacy & Security",
    })
}

/// macOS itself. It charges a grant to the app responsible for the process that asks, so a run
/// from a terminal asks and answers for the terminal.
pub struct SystemGrants;

impl Grants for SystemGrants {
    fn screen_recording(&self) -> bool {
        CGPreflightScreenCaptureAccess()
    }

    fn request(&self, permission: Permission) {
        match permission {
            Permission::Accessibility => {
                // SAFETY: the key is a static the framework defines for the life of the process.
                let prompt = unsafe { kAXTrustedCheckOptionPrompt };
                let options = CFDictionary::from_slices(&[prompt], &[CFBoolean::new(true)]);
                // SAFETY: the option's key is a CFString and its value a CFBoolean, as it asks.
                unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) };
            }
            Permission::ScreenRecording => {
                CGRequestScreenCaptureAccess();
            }
            Permission::Automation(bundle_id) => ask_to_automate(bundle_id),
        }
    }
}

/// macOS asks only about an app that is running; one that is not is asked about when its address
/// is first read.
fn ask_to_automate(bundle_id: &str) {
    let mut target = AEDesc {
        descriptorType: 0,
        dataHandle: ptr::null_mut(),
    };
    // SAFETY: `bundle_id` holds the length given, and `target` is ours to fill.
    let made = unsafe {
        AECreateDesc(
            typeApplicationBundleID,
            bundle_id.as_ptr().cast(),
            bundle_id.len() as _,
            &mut target,
        )
    };
    if made != 0 {
        return;
    }
    // SAFETY: `target` was made just above, and is disposed once.
    unsafe {
        AEDeterminePermissionToAutomateTarget(&target, typeWildCard, typeWildCard, true);
        AEDisposeDesc(&mut target);
    }
}
