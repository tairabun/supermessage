//! `AEDeterminePermissionToAutomateTarget` through `objc2-core-services`: the only `unsafe` code in
//! this crate, each block one Apple Event Manager call.

use std::ptr;

use objc2_core_services::{
    AECreateDesc, AEDesc, AEDeterminePermissionToAutomateTarget, AEDisposeDesc,
    typeApplicationBundleID, typeNull, typeWildCard,
};

const MESSAGES: &str = "com.apple.MobileSMS";

/// The `OSStatus` for sending every Apple Event to Messages. Blocks while the user is asked, so it
/// never runs on the main thread (commands run on the async runtime's threads).
#[allow(unsafe_code)]
pub(crate) fn determine_permission(ask: bool) -> i32 {
    let mut target = AEDesc {
        descriptorType: typeNull,
        dataHandle: ptr::null_mut(),
    };
    // SAFETY: the bundle identifier's bytes are valid for the call, which copies them into
    // `target`, a valid descriptor to write.
    let created = unsafe {
        AECreateDesc(
            typeApplicationBundleID,
            MESSAGES.as_ptr().cast(),
            MESSAGES.len() as _,
            &mut target,
        )
    };
    if created != 0 {
        return created.into();
    }
    // SAFETY: `target` is the address descriptor created above; the wildcard class and id ask
    // about every event.
    let status =
        unsafe { AEDeterminePermissionToAutomateTarget(&target, typeWildCard, typeWildCard, ask) };
    // SAFETY: disposes the descriptor `AECreateDesc` created, once.
    unsafe { AEDisposeDesc(&mut target) };
    status
}
