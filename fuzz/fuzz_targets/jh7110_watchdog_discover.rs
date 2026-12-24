//! `discover` reads bytes firmware wrote, so it must refuse or pass over any of them without a
//! panic. Whatever blob the fuzzer builds, a node `discover` accepts names one of the two
//! bindings and holds at most four clock and reset steps, and a node it refuses says why.

#![no_main]

use jh7110_watchdog::{COMPATIBLE_MAINLINE, COMPATIBLE_VENDOR, DiscoverErrorKind, discover};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(tree) = device_tree_blob::DeviceTreeBlob::from_bytes(data) else {
        return;
    };
    match discover(&tree) {
        Ok(Some(found)) => {
            assert!(
                found.compatible() == COMPATIBLE_MAINLINE
                    || found.compatible() == COMPATIBLE_VENDOR
            );
            assert!(found.clocks_and_resets().plan().steps().len() <= 4);
        }
        Ok(None) => {}
        Err(error) => {
            assert!(!error.to_string().is_empty());
            assert_eq!(
                core::error::Error::source(&error).is_some(),
                matches!(
                    error.kind(),
                    DiscoverErrorKind::UnreadableTree
                        | DiscoverErrorKind::MalformedClocks
                        | DiscoverErrorKind::MalformedResets
                )
            );
        }
    }
});
