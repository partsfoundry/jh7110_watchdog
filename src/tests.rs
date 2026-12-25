//! The crate's host tests.

use jh7110_clock_and_reset::ResetId;

use super::*;

const RADON: &[u8] = include_bytes!("../tests/fixtures/jh7110-watchdog-radon.dtb");
const MAINLINE: &[u8] = include_bytes!("../tests/fixtures/jh7110-watchdog-mainline.dtb");
const DISABLED: &[u8] = include_bytes!("../tests/fixtures/jh7110-watchdog-disabled.dtb");
const RESERVED_THEN_OK: &[u8] =
    include_bytes!("../tests/fixtures/jh7110-watchdog-reserved-then-ok.dtb");
const QEMU_RISCV64_VIRT: &[u8] = include_bytes!("../tests/fixtures/qemu-riscv64-virt.dtb");

/// The binding radon's firmware uses is not the upstream one, and its clocks and resets come from
/// two different provider nodes. Missing either would leave the watchdog unfound or gated.
#[test]
fn radons_vendor_node_gives_the_window_and_all_four_lines_through_clkgen_and_rstgen() {
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(RADON).unwrap();
    let found = discover(&tree).unwrap().unwrap();
    assert_eq!(
        (found.base_physical_address(), found.size_bytes()),
        (0x1307_0000, 0x1_0000)
    );
    assert_eq!(found.compatible(), COMPATIBLE_VENDOR);
    assert_eq!(
        found.clocks_and_resets().plan().steps(),
        &[
            Step::EnableClock(ClockId::new(123)),
            Step::EnableClock(ClockId::new(122)),
            Step::DeassertReset(ResetId::new(109)),
            Step::DeassertReset(ResetId::new(110)),
        ]
    );
}

#[test]
fn mainlines_node_names_the_same_lines_through_syscrg() {
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(MAINLINE).unwrap();
    let found = discover(&tree).unwrap().unwrap();
    assert_eq!(found.base_physical_address(), 0x1307_0000);
    assert_eq!(found.compatible(), COMPATIBLE_MAINLINE);
    assert_eq!(
        found.clocks_and_resets().plan().steps(),
        &[
            Step::EnableClock(ClockId::new(122)),
            Step::EnableClock(ClockId::new(123)),
            Step::DeassertReset(ResetId::new(109)),
            Step::DeassertReset(ResetId::new(110)),
        ]
    );
}

/// A SYS-domain clock enable, as `DeviceSpecifiers` yields it.
fn system(n: u32) -> Result<DeviceSpecifier<'static>, Cause> {
    Ok(DeviceSpecifier::System(Step::EnableClock(ClockId::new(n))))
}

/// A specifier outside the SYS domain names a step `discover` cannot walk, so it is refused, not
/// counted and dropped from the plan.
#[test]
fn a_specifier_outside_the_sys_domain_is_refused() {
    for other in [
        DeviceSpecifier::SystemTopGroup(Step::EnableClock(ClockId::new(1))),
        DeviceSpecifier::AlwaysOn(Step::EnableClock(ClockId::new(1))),
        DeviceSpecifier::Other {
            pointer_handle: 1,
            cells: &[0, 0, 0, 0],
        },
    ] {
        let list: [Result<DeviceSpecifier<'static>, Cause>; 2] = [system(1), Ok(other)];
        assert_eq!(
            ClocksAndResets::from_specifiers(list.into_iter()),
            Err(Cause::UnsupportedSpecifier)
        );
    }
}

/// Four SYS steps fill `ClocksAndResets` and are walked in order; a fifth is refused, not
/// truncated, so no caller arms a watchdog whose last line was dropped.
#[test]
fn a_node_with_more_sys_steps_than_held_is_refused() {
    let found = ClocksAndResets::from_specifiers((1..=4).map(system)).unwrap();
    assert_eq!(
        found.plan().steps(),
        (1..=4)
            .map(|n| Step::EnableClock(ClockId::new(n)))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        ClocksAndResets::from_specifiers((1..=5).map(system)),
        Err(Cause::TooManySteps)
    );
}

/// No constant fallback: a caller finds nothing here, rather than an address to store to at
/// `0x1307_0000`. `Ok(None)` is no watchdog node, and nothing else.
#[test]
fn qemus_virt_board_has_no_watchdog_and_nothing_is_invented() {
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(QEMU_RISCV64_VIRT).unwrap();
    assert_eq!(discover(&tree).unwrap(), None);
}

/// The mainline fixture with the two-cell list that starts at `first_number` cut by its last cell,
/// a no-operation token in its place.
fn with_list_cut(first_number: u8) -> Vec<u8> {
    let mut blob = MAINLINE.to_vec();
    let at = blob
        .windows(16)
        .position(|w| w[..4] == [0, 0, 0, 16] && w[12..16] == [0, 0, 0, first_number])
        .expect("the fixture lists two");
    blob[at + 3] = 12;
    blob[at + 20..at + 24].copy_from_slice(&[0, 0, 0, 4]);
    blob
}

/// The mainline fixture with the watchdog's `reg` property replaced by no-operation tokens.
fn without_window() -> Vec<u8> {
    let mut blob = MAINLINE.to_vec();
    let value = [0, 0, 0, 0, 0x13, 0x07, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0];
    let at = blob
        .windows(16)
        .position(|w| w == value)
        .expect("the fixture has the watchdog's window");
    for token in blob[at - 12..at + 16].as_chunks_mut::<4>().0.iter_mut() {
        *token = [0, 0, 0, 4];
    }
    blob
}

/// The mainline fixture with the watchdog's `reg` cut into two pairs: `soc` counts one cell for
/// each number, so the 16-byte `reg` gives two regions.
fn with_two_windows() -> Vec<u8> {
    let mut blob = MAINLINE.to_vec();
    let value = [0, 0, 0, 0, 0x13, 0x07, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0];
    let at = blob
        .windows(16)
        .position(|w| w == value)
        .expect("the fixture has the watchdog's window");
    let pairs = [0x1307_0000_u32, 0x1_0000, 0x1308_0000, 0x1_0000];
    for (cell, number) in blob[at..at + 16]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(pairs)
    {
        *cell = number.to_be_bytes();
    }
    let strings = u32::from_be_bytes(blob[12..16].try_into().unwrap()) as usize;
    for name in [&b"#address-cells\0"[..], b"#size-cells\0"] {
        let offset = blob[strings..]
            .windows(name.len())
            .position(|w| w == name)
            .expect("the fixture names both cell counts");
        let mut property = vec![0, 0, 0, 3, 0, 0, 0, 4];
        property.extend_from_slice(&u32::try_from(offset).unwrap().to_be_bytes());
        property.extend_from_slice(&[0, 0, 0, 2]);
        while let Some(at) = blob.windows(16).position(|w| w == property) {
            blob[at + 15] = 1;
        }
    }
    blob
}

/// The mainline fixture with a second pair, `start` and `size_bytes`, in the watchdog's `reg`. The
/// pair and three no-operation tokens replace the `clocks` property after it.
fn with_later_pair(start: u64, size_bytes: u64) -> Vec<u8> {
    let mut blob = MAINLINE.to_vec();
    let value = [0, 0, 0, 0, 0x13, 0x07, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0];
    let at = blob
        .windows(16)
        .position(|w| w == value)
        .expect("the fixture has the watchdog's window");
    blob[at - 8..at - 4].copy_from_slice(&32_u32.to_be_bytes());
    blob[at + 16..at + 24].copy_from_slice(&start.to_be_bytes());
    blob[at + 24..at + 32].copy_from_slice(&size_bytes.to_be_bytes());
    for token in blob[at + 32..at + 44].as_chunks_mut::<4>().0.iter_mut() {
        *token = [0, 0, 0, 4];
    }
    blob
}

/// The mainline fixture with the `soc` node's empty `ranges` replaced by no-operation tokens.
fn without_bus_ranges() -> Vec<u8> {
    let mut blob = MAINLINE.to_vec();
    let strings = u32::from_be_bytes(blob[12..16].try_into().unwrap()) as usize;
    let name = blob[strings..]
        .windows(7)
        .position(|w| w == b"ranges\0")
        .expect("the fixture names `ranges`");
    let mut property = Vec::new();
    property.extend_from_slice(&[0, 0, 0, 3]);
    property.extend_from_slice(&[0, 0, 0, 0]);
    property.extend_from_slice(&u32::try_from(name).unwrap().to_be_bytes());
    let at = blob
        .windows(12)
        .position(|w| w == property)
        .expect("the fixture has an empty `ranges`");
    for token in blob[at..at + 12].as_chunks_mut::<4>().0.iter_mut() {
        *token = [0, 0, 0, 4];
    }
    blob
}

/// The mainline fixture with the watchdog's SYS clock provider named as the always-on one, so its
/// clocks are specifiers outside the SYS domain.
fn with_an_unsupported_specifier() -> Vec<u8> {
    let mut blob = MAINLINE.to_vec();
    let at = blob
        .windows(23)
        .position(|w| w == b"starfive,jh7110-syscrg\0")
        .expect("the fixture names the SYS clock provider");
    blob[at..at + 23].copy_from_slice(b"starfive,jh7110-aoncrg\0");
    blob
}

/// The mainline fixture with its `clocks` grown from two specifiers to four, so the node names six
/// SYS-domain steps where `ClocksAndResets` holds four. The `clock-names` property that follows
/// becomes no-operation tokens, which the device tree reader skips.
fn with_more_steps_than_held() -> Vec<u8> {
    let mut blob = MAINLINE.to_vec();
    let at = blob
        .windows(16)
        .position(|w| w[..4] == [0, 0, 0, 16] && w[12..16] == [0, 0, 0, 122])
        .expect("the fixture lists two");
    blob[at..at + 4].copy_from_slice(&32u32.to_be_bytes());
    blob[at + 24..at + 40].copy_from_slice(&[0u8, 0, 0, 1, 0, 0, 0, 122, 0, 0, 0, 1, 0, 0, 0, 123]);
    blob[at + 40..at + 48].copy_from_slice(&[0u8, 0, 0, 4, 0, 0, 0, 4]);
    blob
}

/// **A watchdog whose `clocks` are not whole specifiers is refused, not passed over and not
/// armed**: the node is there, and nothing its list says is trusted. The fixture's list is cut by
/// its last cell, a no-operation token in its place.
#[test]
fn a_watchdog_with_a_partial_clock_list_is_refused() {
    let blob = with_list_cut(122);
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
    let error = discover(&tree).unwrap_err();
    assert_eq!(error.kind(), DiscoverErrorKind::MalformedClocks);
    let source = core::error::Error::source(&error).unwrap();
    let source = source
        .downcast_ref::<jh7110_clock_and_reset::Error<device_tree_blob::Error>>()
        .unwrap();
    assert!(matches!(
        source,
        jh7110_clock_and_reset::Error::PartialSpecifier {
            property: "clocks",
            ..
        }
    ));
}

/// The same refusal for a `resets` list cut by its last cell.
#[test]
fn a_watchdog_with_a_partial_reset_list_is_refused() {
    let blob = with_list_cut(109);
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
    let error = discover(&tree).unwrap_err();
    assert_eq!(error.kind(), DiscoverErrorKind::MalformedResets);
    let source = core::error::Error::source(&error).unwrap();
    let source = source
        .downcast_ref::<jh7110_clock_and_reset::Error<device_tree_blob::Error>>()
        .unwrap();
    assert!(matches!(
        source,
        jh7110_clock_and_reset::Error::PartialSpecifier {
            property: "resets",
            ..
        }
    ));
}

/// A node whose clocks come from outside the SYS domain is refused with no source: nothing was
/// read to fail, the specifier names a step this crate cannot make.
#[test]
fn a_watchdog_with_a_specifier_outside_the_sys_domain_is_refused() {
    let blob = with_an_unsupported_specifier();
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
    let error = discover(&tree).unwrap_err();
    assert_eq!(error.kind(), DiscoverErrorKind::UnsupportedSpecifier);
    assert!(core::error::Error::source(&error).is_none());
}

/// A node naming more SYS steps than are held is refused with no source, rather than armed with
/// the steps past the fourth dropped.
#[test]
fn a_watchdog_with_more_sys_steps_than_held_is_refused() {
    let blob = with_more_steps_than_held();
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
    let error = discover(&tree).unwrap_err();
    assert_eq!(error.kind(), DiscoverErrorKind::TooManySteps);
    assert!(core::error::Error::source(&error).is_none());
}

/// A node with no `reg` is there and gives no window, so it is refused, with no source.
#[test]
fn a_watchdog_with_no_window_is_refused() {
    let blob = without_window();
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
    let error = discover(&tree).unwrap_err();
    assert_eq!(error.kind(), DiscoverErrorKind::NoRegisterWindow);
    assert!(core::error::Error::source(&error).is_none());
}

/// A node whose one region has no size yields no region, so it is refused as one with no `reg`
/// is, with no source.
#[test]
fn a_watchdog_whose_only_region_is_empty_is_refused() {
    let mut blob = MAINLINE.to_vec();
    let value = [0, 0, 0, 0, 0x13, 0x07, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0];
    let at = blob
        .windows(16)
        .position(|w| w == value)
        .expect("the fixture has the watchdog's window");
    blob[at + 8..at + 16].fill(0);
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
    let error = discover(&tree).unwrap_err();
    assert_eq!(error.kind(), DiscoverErrorKind::NoRegisterWindow);
    assert!(core::error::Error::source(&error).is_none());
}

/// A node whose `reg` yields two register windows is refused, so its first region is never
/// mapped. The fixture's 16-byte `reg` gives two regions once `soc` counts one cell for each
/// number.
#[test]
fn a_watchdog_with_two_windows_is_refused() {
    let blob = with_two_windows();
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
    let error = discover(&tree).unwrap_err();
    assert_eq!(error.kind(), DiscoverErrorKind::DuplicateRegisterWindow);
    assert!(core::error::Error::source(&error).is_none());
}

/// A later pair that runs past the address space is the tree's refusal, with its source.
#[test]
fn a_watchdog_with_a_malformed_later_pair_is_an_unreadable_tree() {
    let blob = with_later_pair(u64::MAX, 0x1_0000);
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
    let error = discover(&tree).unwrap_err();
    assert_eq!(error.kind(), DiscoverErrorKind::UnreadableTree);
    let source = core::error::Error::source(&error).unwrap();
    let source = source.downcast_ref::<device_tree_blob::Error>().unwrap();
    assert_eq!(source.kind(), device_tree_blob::ErrorKind::RegionOverflow);
}

/// A zero-length later pair is no region, so the node keeps its one window.
#[test]
fn a_watchdog_with_a_zero_length_later_pair_is_found() {
    let blob = with_later_pair(0x1308_0000, 0);
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
    let found = discover(&tree).unwrap().expect("an enabled watchdog node");
    assert_eq!(found.base_physical_address(), 0x1307_0000);
    assert_eq!(found.size_bytes(), 0x1_0000);
}

/// The device tree crate's error is reachable through `source()`, and only there.
#[test]
fn a_tree_error_keeps_its_source() {
    let blob = without_bus_ranges();
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
    let error = discover(&tree).unwrap_err();
    assert_eq!(error.kind(), DiscoverErrorKind::UnreadableTree);
    let source = core::error::Error::source(&error).unwrap();
    let source = source.downcast_ref::<device_tree_blob::Error>().unwrap();
    assert_eq!(source.kind(), device_tree_blob::ErrorKind::Untranslatable);
}

/// A caller reports each refusal differently, so each says its own cause.
#[test]
fn each_discover_refusal_says_its_own_cause() {
    let say = |blob: Vec<u8>| {
        let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).unwrap();
        discover(&tree).unwrap_err().to_string()
    };
    let says = [
        say(with_list_cut(122)),
        say(with_list_cut(109)),
        say(without_window()),
        say(with_two_windows()),
        say(without_bus_ranges()),
        say(with_an_unsupported_specifier()),
        say(with_more_steps_than_held()),
    ];
    assert_eq!(
        says,
        [
            "the watchdog node's clocks list is malformed",
            "the watchdog node's resets list is malformed",
            "the watchdog node has no register window",
            "the watchdog node has more than one register window",
            "the device tree cannot be read at the watchdog node",
            "the watchdog node names a clock or reset specifier that is not a SYS-domain step",
            "the watchdog node names more SYS-domain steps than are held",
        ]
    );
    let distinct: std::collections::BTreeSet<_> = says.iter().collect();
    assert_eq!(distinct.len(), 7);
}

/// A write before the unlock is silently dropped by the block, and a sequence that ends
/// unlocked leaves the timer open to any stray store.
#[test]
fn every_sequence_unlocks_first_and_locks_last() {
    for seq in [
        &arm_sequence(7)[..],
        &pet_sequence()[..],
        &disarm_sequence()[..],
    ] {
        assert_eq!(seq[0], UNLOCK);
        assert_eq!(seq[seq.len() - 1], RELOCK);
        assert!(!seq[1..seq.len() - 1].iter().any(|a| matches!(
            a,
            Access::Write {
                offset: LOCK_REGISTER,
                ..
            }
        )));
    }
}

#[test]
fn arming_stops_the_timer_before_loading_and_starts_it_last_with_reset_already_on() {
    let seq = arm_sequence(0x1234);
    let at = |want: Access| seq.iter().position(|&a| a == want).unwrap();
    let stop = at(Access::Clear {
        offset: CONTROL_REGISTER,
        mask: CONTROL_ENABLE,
    });
    let reset_on = at(Access::Set {
        offset: CONTROL_REGISTER,
        mask: CONTROL_RESET_ENABLE,
    });
    let clear = at(CLEAR_INTERRUPT);
    let load = at(Access::Write {
        offset: RELOAD_COUNT_REGISTER,
        value: 0x1234,
    });
    let start = at(Access::Set {
        offset: CONTROL_REGISTER,
        mask: CONTROL_ENABLE,
    });
    // A stale interrupt left set would make the very first zero the resetting one.
    assert!(stop < clear && clear < load && load < start);
    assert!(reset_on < start);
}

/// The offsets, key and control bits as NetBSD's `jh7110_wdt.c` (revision 1.2) and Arm's `SP805`
/// manual give them: only a literal here pins them, since every sequence reads the constants.
#[test]
fn register_layout_matches_the_driver_and_the_arm_manual() {
    assert_eq!(
        (
            RELOAD_COUNT_REGISTER,
            REMAINING_COUNT_REGISTER,
            CONTROL_REGISTER,
            INTERRUPT_CLEAR_REGISTER,
            MASKED_INTERRUPT_STATUS_REGISTER,
            LOCK_REGISTER,
        ),
        (0x000, 0x004, 0x008, 0x00c, 0x014, 0xc00)
    );
    assert_eq!(UNLOCK_KEY, 0x1acc_e551);
    assert_eq!((CONTROL_ENABLE, CONTROL_RESET_ENABLE), (1, 2));
}

#[test]
fn a_pet_clears_the_interrupt_so_a_first_expiry_does_not_carry_into_a_reset() {
    assert_eq!(pet_sequence()[1], CLEAR_INTERRUPT);
}

/// The clear alone reloads the counter from `RELOAD_COUNT_REGISTER` (`SP805`), so a pet writes nothing
/// else, and above all not `RELOAD_COUNT_REGISTER`, which `arm_sequence` alone sets.
#[test]
fn a_pet_is_the_unlock_the_clear_and_the_relock_and_nothing_else() {
    assert_eq!(pet_sequence(), [UNLOCK, CLEAR_INTERRUPT, RELOCK]);
}

#[test]
fn sixty_seconds_is_two_counts_of_thirty_at_the_oscillator() {
    let load = load_for(60, CORE_CLOCK_HERTZ).unwrap();
    assert_eq!(load, 720_000_000);
    assert_eq!(reset_after_tenths(load, CORE_CLOCK_HERTZ), 600);
}

#[test]
fn the_longest_reset_is_about_357_seconds_and_longer_is_refused() {
    assert_eq!(maximum_reset_after_seconds(CORE_CLOCK_HERTZ), 357);
    assert!(load_for(357, CORE_CLOCK_HERTZ).is_ok());
    assert_eq!(load_for(358, CORE_CLOCK_HERTZ), Err(LoadError::TooLarge));
    assert_eq!(load_for(0, CORE_CLOCK_HERTZ), Err(LoadError::Zero));
}

/// The failure the measurement exists for: a gated core clock reads a frozen count, and arming
/// it would leave a timer that can never fire.
#[test]
fn a_halted_or_reloaded_counter_measures_zero_and_is_refused() {
    assert_eq!(measured_hertz(5_000, 5_000, 400_000, 4_000_000), 0);
    assert_eq!(measured_hertz(5_000, 6_000, 400_000, 4_000_000), 0);
    assert!(!rate_agrees(0, CORE_CLOCK_HERTZ));
}

/// A rate past `u64::MAX` saturates; truncating it to 64 bits would answer a small, wrong rate.
#[test]
fn a_rate_past_the_largest_answers_the_largest() {
    assert_eq!(measured_hertz(u32::MAX, 0, 1, u64::MAX), u64::MAX);
    assert_eq!(measured_hertz(2, 0, 1, 1 << 63), u64::MAX);
}

#[test]
fn a_counter_on_the_oscillator_agrees_and_one_on_half_of_it_does_not() {
    // 100 ms of radon's 4 MHz timer.
    let at = |ticks: u32| measured_hertz(720_000_000, 720_000_000 - ticks, 400_000, 4_000_000);
    assert_eq!(at(2_400_000), 24_000_000);
    assert!(rate_agrees(at(2_400_000), CORE_CLOCK_HERTZ));
    assert!(rate_agrees(at(2_350_000), CORE_CLOCK_HERTZ));
    assert!(!rate_agrees(at(1_200_000), CORE_CLOCK_HERTZ));
}

/// Comparing a sequence against `RELOCK` cannot catch a `RELOCK` that writes the key itself,
/// which would leave the watchdog unlocked after every sequence.
#[test]
fn relocking_writes_something_other_than_the_key() {
    let Access::Write { offset, value } = disarm_sequence()[2] else {
        panic!("the last access is not a store");
    };
    assert_eq!(offset, LOCK_REGISTER);
    assert_ne!(value, UNLOCK_KEY);
}

/// `SP805`'s `INTEN` at bit 0 and `RESEN` at bit 1, as NetBSD's `jh7110_wdt.c` has them. With the
/// reset bit wrong, the arm sequence sets nothing that resets and the wedge is never recovered.
#[test]
fn the_control_bits_put_enable_at_bit_0_and_reset_at_bit_1() {
    assert_eq!((CONTROL_ENABLE, CONTROL_RESET_ENABLE), (0b01, 0b10));
}

/// At a 1 Hz clock, `2 * u32::MAX` seconds is exactly a full register.
#[test]
fn the_largest_count_the_register_holds_is_accepted() {
    let full = 2 * u64::from(u32::MAX);
    assert_eq!(load_for(full, 1), Ok(u32::MAX));
    assert_eq!(load_for(full + 2, 1), Err(LoadError::TooLarge));
}

/// A counter on a faster clock than the count assumes resets early, before the caller has stalled.
#[test]
fn a_counter_running_fast_is_refused_too() {
    assert!(!rate_agrees(2 * CORE_CLOCK_HERTZ, CORE_CLOCK_HERTZ));
    assert!(!rate_agrees(
        CORE_CLOCK_HERTZ + CORE_CLOCK_HERTZ / 10,
        CORE_CLOCK_HERTZ
    ));
}

/// A time under two ticks halves to zero, which would reset at once, and a zero rate has no ticks.
#[test]
fn a_time_under_two_ticks_is_zero_and_says_so() {
    assert_eq!(load_for(1, 1), Err(LoadError::Zero));
    assert_eq!(load_for(60, 0), Err(LoadError::Zero));
}

/// The product of the time and the rate is checked, so ticks past 64 bits are refused as too
/// large, not wrapped to a small count.
#[test]
fn ticks_past_64_bits_are_too_large() {
    assert_eq!(load_for(u64::MAX, 2), Err(LoadError::TooLarge));
}

/// A caller lengthens the time for one refusal and shortens it for the other, so each says which.
#[test]
fn each_refusal_says_its_own_cause() {
    let zero = LoadError::Zero.to_string();
    let too_large = LoadError::TooLarge.to_string();
    assert_eq!(zero, "the count for this time and rate is zero");
    assert_eq!(
        too_large,
        "the count for this time and rate does not fit the load register"
    );
    assert_ne!(zero, too_large);
}

/// Firmware that disables the watchdog owns it, and arming it would reset the board under the
/// firmware.
#[test]
fn a_disabled_watchdog_is_passed_over() {
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(DISABLED).unwrap();
    assert_eq!(discover(&tree).unwrap(), None);
}

/// A node passed over hands the search to the next node of the same binding, and `"ok"` is usable.
#[test]
fn a_reserved_node_hands_the_search_to_the_next_usable_one() {
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(RESERVED_THEN_OK).unwrap();
    let found = discover(&tree).unwrap().unwrap();
    assert_eq!(found.base_physical_address(), 0x1308_0000);
    assert_eq!(found.compatible(), COMPATIBLE_MAINLINE);
}

/// The value is a string with its terminating zero, so a value without it, an empty one and one
/// with an extra zero are not `okay` or `ok`.
#[test]
fn only_absent_okay_and_ok_are_usable() {
    assert!(status_is_okay(None));
    assert!(status_is_okay(Some(b"okay\0")));
    assert!(status_is_okay(Some(b"ok\0")));
    for refused in [
        &b"disabled\0"[..],
        b"reserved\0",
        b"fail\0",
        b"fail-sss\0",
        b"okay",
        b"",
        b"okay\0\0",
    ] {
        assert!(!status_is_okay(Some(refused)), "{refused:?}");
    }
}

/// A caller keys a table by a refusal or keeps one after returning it.
#[test]
fn the_value_types_are_copy_and_hash() {
    fn is_a_copyable_key<T: Copy + Eq + core::hash::Hash>() {}
    is_a_copyable_key::<Access>();
    is_a_copyable_key::<LoadError>();
    is_a_copyable_key::<ClocksAndResets>();
    is_a_copyable_key::<Discovered>();
    is_a_copyable_key::<DiscoverError>();
    is_a_copyable_key::<DiscoverErrorKind>();
}
