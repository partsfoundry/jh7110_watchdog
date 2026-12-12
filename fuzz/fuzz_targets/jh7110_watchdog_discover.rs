//! `discover` reads bytes firmware wrote, so it must refuse or pass over any of them without a
//! panic. Whatever blob the fuzzer builds, a node `discover` accepts names one of the two
//! bindings and holds at most four clock and reset steps.

#![no_main]

use jh7110_watchdog::{discover, COMPATIBLE_MAINLINE, COMPATIBLE_VENDOR};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(tree) = device_tree_blob::DeviceTreeBlob::from_bytes(data) else {
        return;
    };
    let Ok(Some(found)) = discover(&tree) else {
        return;
    };
    assert!(found.compatible == COMPATIBLE_MAINLINE || found.compatible == COMPATIBLE_VENDOR);
    assert!(found.clocks_and_resets.plan().steps().len() <= 4);
});
