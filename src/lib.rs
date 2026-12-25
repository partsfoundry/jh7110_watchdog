#![cfg_attr(not(test), no_std)]
//! **The `StarFive` JH7110's watchdog, as pure logic**: its register offsets, the arm, pet and
//! disarm sequences, the timing arithmetic, and the device-tree query that finds it and its clocks.
//! The caller maps the window and walks each sequence's [`Access`]es with volatile accesses; this
//! crate touches no register.
//!
//! The block resembles Arm's `PrimeCell` watchdog module, part `SP805`, whose technical reference
//! manual is Arm document `DDI 0270`: its registers follow that part's layout, though it is not
//! shown to be that part. It counts down twice before it resets, so [`load_for`] halves the time
//! asked for. Writes are refused until [`UNLOCK_KEY`] is in [`LOCK_REGISTER`], so each sequence
//! unlocks first and locks last. Sources: NetBSD's `sys/arch/riscv/starfive/jh7110_wdt.c`
//! (revision 1.2, commit `e1ebb1113568`) for the offsets, the control bits and the three
//! sequences; Arm's `DDI 0270` for what each `SP805` register does; NetBSD's
//! `sys/arch/riscv/starfive/jh7110_clkc.c` (revision 1.8, commit `f8eb5459e242`) for the core
//! clock's parent and the clock numbers; the JH7110 technical reference manual (`StarFive`
//! document `JH7110-TRMEN-001`, preliminary version 2) for the clock's rate and the reset numbers;
//! and `StarFive`'s U-Boot `jh7110.dtsi` for the vendor binding. OpenBSD has no driver for this
//! block.
//!
//! Name: ratified 2026-12-16 (UTC).

//! # Examples
//!
//! ```
//! use jh7110_watchdog::{Access, CORE_CLOCK_HERTZ, RELOAD_COUNT_REGISTER, arm_sequence, load_for};
//!
//! let load = load_for(60, CORE_CLOCK_HERTZ)?;
//! let mut window = [0_u32; 0x1000 / 4];
//! for access in arm_sequence(load) {
//!     match access {
//!         Access::Write { offset, value } => window[offset as usize / 4] = value,
//!         Access::Set { offset, mask } => window[offset as usize / 4] |= mask,
//!         Access::Clear { offset, mask } => window[offset as usize / 4] &= !mask,
//!     }
//! }
//! assert_eq!(window[RELOAD_COUNT_REGISTER as usize / 4], load);
//! # Ok::<(), jh7110_watchdog::LoadError>(())
//! ```

//! # BUGS
//!
//! - Run on one `VisionFive` 2 board, netbooted only (2026-10-22); a reset back into a card boot is
//!   unseen. QEMU has no model of this block, so only a board tests the reset.
//! - No reset-cause register is known, so a second boot cannot say the watchdog ended the first.
//! - The core clock's rate is the clock driver's, not the tree's; [`rate_agrees`] checks it.
//! - [`pet_sequence`] has run on that board only with the count near full (2026-12-03): clearing
//!   a pending first expiry is unseen. It relies on `SP805`'s
//!   reload when [`INTERRUPT_CLEAR_REGISTER`] is written, as NetBSD's `jh7110_wdt_tickle` does.

// Runs the README's example as a doctest, so a stranger's first copy of it compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

use jh7110_clock_and_reset::{
    ClockId, DeviceProperties, DeviceSpecifier, DeviceSpecifiers, Plan, Step, System,
};

/// `WDOGLOAD`: the count the timer starts from, and reloads from at each zero.
///
/// Name: ratified 2026-12-25 (UTC).
#[doc(alias = "WDOGLOAD")]
pub const RELOAD_COUNT_REGISTER: u32 = 0x000;
/// `WDOGVALUE`: the count now. Read only.
///
/// Name: ratified 2026-12-25 (UTC).
#[doc(alias = "WDOGVALUE")]
pub const REMAINING_COUNT_REGISTER: u32 = 0x004;
/// `WDOGCONTROL`: [`CONTROL_ENABLE`] and [`CONTROL_RESET_ENABLE`].
///
/// Name: ratified 2026-12-25 (UTC).
#[doc(alias = "WDOGCONTROL")]
pub const CONTROL_REGISTER: u32 = 0x008;
/// `WDOGINTCLR`: any write clears the interrupt and reloads the counter from
/// [`RELOAD_COUNT_REGISTER`].
///
/// Name: ratified 2026-12-25 (UTC).
#[doc(alias = "WDOGINTCLR")]
pub const INTERRUPT_CLEAR_REGISTER: u32 = 0x00c;
/// `WDOGMIS`: nonzero while the first expiry's interrupt is raised, so the next zero resets. Arm's
/// `SP805` manual calls offset `0x014` `WDOGMIS`, the masked interrupt status, and NetBSD's
/// `jh7110_wdt.c` calls it `JH7110_WDT_MIS`.
///
/// Name: ratified 2026-12-25 (UTC).
#[doc(alias = "interrupt status")]
#[doc(alias = "masked interrupt status")]
#[doc(alias = "WDOGMIS")]
pub const MASKED_INTERRUPT_STATUS_REGISTER: u32 = 0x014;
/// `WDOGLOCK`: [`UNLOCK_KEY`] opens every other register to writes; anything else closes them.
///
/// Name: ratified 2026-12-25 (UTC).
#[doc(alias = "WDOGLOCK")]
pub const LOCK_REGISTER: u32 = 0xc00;
/// The unlock key of the `SP805` layout (Arm `DDI 0270`), which this block shares.
///
/// Name: ratified 2026-12-16 (UTC).
pub const UNLOCK_KEY: u32 = 0x1acc_e551;
/// Bit 0 of [`CONTROL_REGISTER`]: the counter runs and its interrupt is live. `SP805`'s `INTEN`,
/// NetBSD's `JH7110_WDT_CONTROL_INTEN`.
///
/// Name: ratified 2026-12-16 (UTC).
pub const CONTROL_ENABLE: u32 = 0b01;
/// Bit 1 of [`CONTROL_REGISTER`]: the second expiry asserts reset. `SP805`'s `RESEN`, NetBSD's
/// `JH7110_WDT_CONTROL_RESEN`.
///
/// Name: ratified 2026-12-16 (UTC).
pub const CONTROL_RESET_ENABLE: u32 = 1 << 1;

/// The part of the 64 KiB window the driver touches: every register above, [`LOCK_REGISTER`] last, is
/// in the first page.
///
/// Name: ratified 2026-12-16 (UTC).
pub const WINDOW_USED_BYTES: u64 = 0x1000;

/// `wdt_core`'s rate: the 24 megahertz oscillator it gates. NetBSD's `jh7110_clkc.c` declares
/// `wdt_core` a gate whose parent is `osc`; the technical reference manual's `SYS CRG` table 124
/// (`Clock WDT`, offset `0x1ec`) gives it only a gate bit and no divider, and its `System PLL`
/// section gives the crystal reference as 24 megahertz.
///
/// Name: ratified 2026-12-16 (UTC).
pub const CORE_CLOCK_HERTZ: u64 = 24_000_000;

/// The binding NetBSD's `jh7110_wdt.c` matches (its `compat_data`). The block's 64 KiB window is
/// at `0x1307_0000`, the `WDT` row of the technical reference manual's system memory map.
///
/// Name: ratified 2026-12-16 (UTC).
pub const COMPATIBLE_MAINLINE: &[u8] = b"starfive,jh7110-wdt";
/// The binding `StarFive`'s U-Boot uses, `wdog@13070000`, which is the tree the `VisionFive` 2's
/// vendor firmware hands the operating system. Tried second, for the reason
/// `jh7110_clock_and_reset::RegisterWindow` gives.
///
/// Name: ratified 2026-12-16 (UTC).
pub const COMPATIBLE_VENDOR: &[u8] = b"starfive,dskit-wdt";

/// One register access in a sequence the caller walks in order.
///
/// Name: ratified 2026-12-16 (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    /// Store `value` at `offset`.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    Write {
        /// Byte offset in the window.
        ///
        /// Name: ratified 2026-12-16 (UTC).
        offset: u32,
        /// The word stored.
        ///
        /// Name: ratified 2026-12-16 (UTC).
        value: u32,
    },
    /// Read the word at `offset`, set `mask`, store it back.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    Set {
        /// Byte offset in the window.
        ///
        /// Name: ratified 2026-12-16 (UTC).
        offset: u32,
        /// The bits set.
        ///
        /// Name: ratified 2026-12-16 (UTC).
        mask: u32,
    },
    /// Read the word at `offset`, clear `mask`, store it back.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    Clear {
        /// Byte offset in the window.
        ///
        /// Name: ratified 2026-12-16 (UTC).
        offset: u32,
        /// The bits cleared.
        ///
        /// Name: ratified 2026-12-16 (UTC).
        mask: u32,
    },
}

const UNLOCK: Access = Access::Write {
    offset: LOCK_REGISTER,
    value: UNLOCK_KEY,
};
const RELOCK: Access = Access::Write {
    offset: LOCK_REGISTER,
    value: !UNLOCK_KEY,
};
const CLEAR_INTERRUPT: Access = Access::Write {
    offset: INTERRUPT_CLEAR_REGISTER,
    value: 1,
};

/// **Arm the watchdog with `load`**, NetBSD's `jh7110_wdt_start`: stop it first so a timer
/// firmware left running cannot expire mid-sequence, enable the reset, clear a stale interrupt
/// (which would otherwise make the next zero the resetting one), load the count, and only then
/// start it.
///
/// # Examples
///
/// ```
/// use jh7110_watchdog::{Access, LOCK_REGISTER, RELOAD_COUNT_REGISTER, UNLOCK_KEY, arm_sequence};
///
/// let sequence = arm_sequence(720_000_000);
/// assert_eq!(sequence[0], Access::Write { offset: LOCK_REGISTER, value: UNLOCK_KEY });
/// let count = Access::Write { offset: RELOAD_COUNT_REGISTER, value: 720_000_000 };
/// assert!(sequence.contains(&count));
/// ```
///
/// Name: ratified 2026-12-16 (UTC).
#[must_use]
pub const fn arm_sequence(load: u32) -> [Access; 7] {
    [
        UNLOCK,
        Access::Clear {
            offset: CONTROL_REGISTER,
            mask: CONTROL_ENABLE,
        },
        Access::Set {
            offset: CONTROL_REGISTER,
            mask: CONTROL_RESET_ENABLE,
        },
        CLEAR_INTERRUPT,
        Access::Write {
            offset: RELOAD_COUNT_REGISTER,
            value: load,
        },
        Access::Set {
            offset: CONTROL_REGISTER,
            mask: CONTROL_ENABLE,
        },
        RELOCK,
    ]
}

/// **Pet it**, NetBSD's `jh7110_wdt_tickle`: clear the interrupt. `SP805` reloads the counter from
/// [`RELOAD_COUNT_REGISTER`] on any write to `WDOGINTCLR`, and the clear drops a first expiry, so
/// nothing else is written.
///
/// # Examples
///
/// ```
/// use jh7110_watchdog::{Access, INTERRUPT_CLEAR_REGISTER, RELOAD_COUNT_REGISTER, pet_sequence};
///
/// let sequence = pet_sequence();
/// assert!(sequence.contains(&Access::Write { offset: INTERRUPT_CLEAR_REGISTER, value: 1 }));
/// assert!(!sequence.iter().any(|a| matches!(
///     a,
///     Access::Write { offset: RELOAD_COUNT_REGISTER, .. }
/// )));
/// ```
///
/// Name: ratified 2026-12-16 (UTC).
#[must_use]
pub const fn pet_sequence() -> [Access; 3] {
    [UNLOCK, CLEAR_INTERRUPT, RELOCK]
}

/// **Stop it**, NetBSD's `jh7110_wdt_stop`: the counter halts and neither expiry can happen.
///
/// # Examples
///
/// ```
/// use jh7110_watchdog::{Access, CONTROL_REGISTER, CONTROL_ENABLE, disarm_sequence};
///
/// let stop = Access::Clear { offset: CONTROL_REGISTER, mask: CONTROL_ENABLE };
/// assert!(disarm_sequence().contains(&stop));
/// ```
///
/// Name: ratified 2026-12-16 (UTC).
#[must_use]
pub const fn disarm_sequence() -> [Access; 3] {
    [
        UNLOCK,
        Access::Clear {
            offset: CONTROL_REGISTER,
            mask: CONTROL_ENABLE,
        },
        RELOCK,
    ]
}

/// **Why [`load_for`] gives no count.**
///
/// Name: ratified 2026-12-16 (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LoadError {
    /// The time asked for is under two ticks at the rate, so half its ticks is zero, and a zero
    /// count would reset at once. A rate of zero lands here.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    Zero,
    /// The count does not fit the 32-bit load register: the time asked for is longer than
    /// [`maximum_reset_after_seconds`], or its ticks overflow 64 bits.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    TooLarge,
}

impl core::fmt::Display for LoadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            LoadError::Zero => "the count for this time and rate is zero",
            LoadError::TooLarge => {
                "the count for this time and rate does not fit the load register"
            }
        })
    }
}

impl core::error::Error for LoadError {}

/// **The count that resets `reset_after_seconds` after the last pet**, at `hertz`: half the ticks,
/// because the block counts twice.
///
/// # Errors
///
/// - [`LoadError::Zero`] when the time is under two ticks at the rate, so half its ticks is zero.
/// - [`LoadError::TooLarge`] when the count does not fit the 32-bit load register, or the ticks
///   overflow 64 bits.
///
/// # Examples
///
/// ```
/// use jh7110_watchdog::{CORE_CLOCK_HERTZ, LoadError, load_for};
///
/// assert_eq!(load_for(60, CORE_CLOCK_HERTZ)?, 720_000_000);
/// assert_eq!(load_for(0, CORE_CLOCK_HERTZ), Err(LoadError::Zero));
/// # Ok::<(), LoadError>(())
/// ```
///
/// Name: ratified 2026-12-16 (UTC).
pub const fn load_for(reset_after_seconds: u64, hertz: u64) -> Result<u32, LoadError> {
    let Some(ticks) = reset_after_seconds.checked_mul(hertz) else {
        return Err(LoadError::TooLarge);
    };
    let load = ticks / 2;
    if load == 0 {
        Err(LoadError::Zero)
    } else if load > u32::MAX as u64 {
        Err(LoadError::TooLarge)
    } else {
        Ok(load as u32)
    }
}

/// The time from a pet to the reset for `load` at `hertz`, in tenths of a second, rounded down.
/// Zero when `hertz` is zero.
///
/// # Examples
///
/// ```
/// use jh7110_watchdog::{CORE_CLOCK_HERTZ, reset_after_tenths};
///
/// assert_eq!(reset_after_tenths(720_000_000, CORE_CLOCK_HERTZ), 600);
/// ```
///
/// Name: ratified 2026-12-16 (UTC).
#[must_use]
pub const fn reset_after_tenths(load: u32, hertz: u64) -> u64 {
    if hertz == 0 {
        return 0;
    }
    2 * load as u64 * 10 / hertz
}

/// The longest reset this block can arm at `hertz`, in whole seconds.
///
/// # Examples
///
/// ```
/// use jh7110_watchdog::{CORE_CLOCK_HERTZ, maximum_reset_after_seconds};
///
/// assert_eq!(maximum_reset_after_seconds(CORE_CLOCK_HERTZ), 357);
/// ```
///
/// Name: ratified 2026-12-16 (UTC).
#[must_use]
pub const fn maximum_reset_after_seconds(hertz: u64) -> u64 {
    if hertz == 0 {
        return 0;
    }
    2 * u32::MAX as u64 / hertz
}

/// **The counter's rate as measured**: it fell from `before` to `after` while a timer the caller
/// trusts advanced `elapsed` ticks of `timer_hertz`. A counter that did not move, or moved up (it
/// reloaded), measures zero. A rate past `u64::MAX` answers `u64::MAX`.
///
/// # Examples
///
/// ```
/// use jh7110_watchdog::measured_hertz;
///
/// // 400,000 ticks are 100 milliseconds of a 4 megahertz timer.
/// assert_eq!(measured_hertz(720_000_000, 717_600_000, 400_000, 4_000_000), 24_000_000);
/// ```
///
/// Name: ratified 2026-12-16 (UTC).
#[must_use]
pub const fn measured_hertz(before: u32, after: u32, elapsed: u64, timer_hertz: u64) -> u64 {
    if elapsed == 0 || after >= before {
        return 0;
    }
    let hertz = (before - after) as u128 * timer_hertz as u128 / elapsed as u128;
    if hertz > u64::MAX as u128 {
        u64::MAX
    } else {
        hertz as u64
    }
}

/// **Does the measured rate agree with the rate the count was computed for?** Within 5 %: wide
/// enough for a measurement over a fraction of a second, narrow enough that a counter on the wrong
/// clock (a divided bus clock, or a halted one) is refused rather than armed at the wrong time.
///
/// # Examples
///
/// ```
/// use jh7110_watchdog::{CORE_CLOCK_HERTZ, rate_agrees};
///
/// assert!(rate_agrees(23_500_000, CORE_CLOCK_HERTZ));
/// assert!(!rate_agrees(12_000_000, CORE_CLOCK_HERTZ));
/// ```
///
/// Name: ratified 2026-12-16 (UTC).
#[must_use]
pub const fn rate_agrees(measured_hertz: u64, expected_hertz: u64) -> bool {
    let slack_hertz = expected_hertz / 20;
    measured_hertz >= expected_hertz - slack_hertz
        && measured_hertz <= expected_hertz.saturating_add(slack_hertz)
}

/// The steps [`ClocksAndResets`] holds: the published trees name two clocks and two resets.
/// [`discover`] refuses a node naming more.
const MAXIMUM_STEPS: usize = 4;

/// **The watchdog node's clocks and resets, as steps of the system (SYS) clock and reset domain**,
/// clocks first. It holds at most four such steps. [`discover`] refuses a node naming more, or a
/// specifier outside the SYS domain, rather than answer a plan with steps dropped.
///
/// Name: ratified 2026-12-16 (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ClocksAndResets {
    steps: [Step<System>; MAXIMUM_STEPS],
    step_entries: usize,
}

impl ClocksAndResets {
    /// The steps to walk, clocks before resets.
    ///
    /// # Examples
    ///
    /// ```
    /// use jh7110_clock_and_reset::Step;
    /// use jh7110_watchdog::discover;
    ///
    /// let blob = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),
    ///     "/tests/fixtures/jh7110-watchdog-mainline.dtb"));
    /// let tree = device_tree_blob::DeviceTreeBlob::from_bytes(blob).expect("a well-formed blob");
    /// let found = discover(&tree).expect("a usable node").expect("a watchdog node");
    /// let plan = found.clocks_and_resets().plan();
    /// assert_eq!(plan.steps().len(), 4);
    /// assert!(matches!(plan.steps()[0], Step::EnableClock(_)));
    /// ```
    ///
    /// Name: ratified 2026-12-16 (UTC).
    #[must_use]
    pub fn plan(&self) -> Plan<'_, System> {
        Plan::new(&self.steps[..self.step_entries])
    }

    /// The steps `specifiers` names, or its first error: a specifier outside the SYS domain, or a
    /// fifth SYS-domain step.
    fn from_specifiers<'a>(
        specifiers: impl Iterator<Item = Result<DeviceSpecifier<'a>, Cause>>,
    ) -> Result<Self, Cause> {
        let mut found = ClocksAndResets {
            steps: [Step::EnableClock(ClockId::new(0)); MAXIMUM_STEPS],
            step_entries: 0,
        };
        for specifier in specifiers {
            let DeviceSpecifier::System(step) = specifier? else {
                return Err(Cause::UnsupportedSpecifier);
            };
            if let Some(slot) = found.steps.get_mut(found.step_entries) {
                *slot = step;
                found.step_entries += 1;
            } else {
                return Err(Cause::TooManySteps);
            }
        }
        Ok(found)
    }
}

/// What [`discover`] found. Only [`discover`] builds one, and its fields are read through
/// accessors, so a later field breaks no caller.
///
/// # Examples
///
/// ```
/// use jh7110_watchdog::{COMPATIBLE_MAINLINE, discover};
///
/// let blob = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),
///     "/tests/fixtures/jh7110-watchdog-mainline.dtb"));
/// let tree = device_tree_blob::DeviceTreeBlob::from_bytes(blob).expect("a well-formed blob");
/// let found = discover(&tree).expect("a usable node").expect("a watchdog node");
/// assert_eq!(found.base_physical_address(), 0x1307_0000);
/// assert_eq!(found.size_bytes(), 0x1_0000);
/// assert_eq!(found.compatible(), COMPATIBLE_MAINLINE);
/// ```
///
/// Name: ratified 2026-12-16 (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Discovered {
    /// Physical base of the window.
    base_physical_address: u64,
    /// The window's size in bytes.
    size_bytes: u64,
    /// The binding that matched.
    compatible: &'static [u8],
    /// The clocks and resets of the node.
    clocks_and_resets: ClocksAndResets,
}

impl Discovered {
    /// Physical base of the watchdog's window, from the one region of the node's `reg` whose size
    /// is not zero. [`discover`] refuses a node whose `reg` yields a second region.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    #[must_use]
    pub const fn base_physical_address(&self) -> u64 {
        self.base_physical_address
    }

    /// The window's size in bytes, as the tree states it.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    #[must_use]
    pub const fn size_bytes(&self) -> u64 {
        self.size_bytes
    }

    /// Which binding matched.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    #[must_use]
    pub const fn compatible(&self) -> &'static [u8] {
        self.compatible
    }

    /// The node's own clocks and resets, as SYS-domain steps, clocks first.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    #[must_use]
    pub const fn clocks_and_resets(&self) -> &ClocksAndResets {
        &self.clocks_and_resets
    }
}

/// **Why [`discover`] refuses a watchdog node it found.** A node that is there and cannot be used
/// is told apart from no node at all, which is `Ok(None)`. [`DiscoverError::kind`] says which
/// case; the error of the crate that read the tree, when there is one, is its
/// [`source`](core::error::Error::source).
///
/// Name: ratified 2026-12-16 (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct DiscoverError {
    cause: Cause,
}

/// What a [`DiscoverError`] holds. Private, so a dependency's error type is never part of this
/// crate's interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Cause {
    /// The tree could not be read at the node.
    Tree(device_tree_blob::Error),
    /// An enabled node's `reg` is absent or yields no region.
    NoRegisterWindow,
    /// An enabled node's `reg` yields more than one region.
    MultipleRegisterRegions,
    /// The node's `clocks` are not whole specifiers.
    Clocks(jh7110_clock_and_reset::Error<device_tree_blob::Error>),
    /// The node's `resets` are not whole specifiers.
    Resets(jh7110_clock_and_reset::Error<device_tree_blob::Error>),
    /// The node named more SYS-domain clock and reset steps than are held.
    TooManySteps,
    /// The node named a clock or reset specifier that is not a SYS-domain step.
    UnsupportedSpecifier,
}

/// **The case of a [`DiscoverError`].**
///
/// Name: ratified 2026-12-16 (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DiscoverErrorKind {
    /// The blob is malformed, the node's window sits behind a bus the tree does not translate to a
    /// physical address, or a clock or reset provider's pointer handle cannot be looked up. The
    /// device tree crate's error is the source.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    UnreadableTree,
    /// An enabled node's `reg` is absent or yields no region. There is no source.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    NoRegisterWindow,
    /// The node's `clocks` are not whole specifiers, so nothing the list says is trusted.
    /// `jh7110_clock_and_reset`'s error is the source.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    MalformedClocks,
    /// The node's `resets` are not whole specifiers, so nothing the list says is trusted.
    /// `jh7110_clock_and_reset`'s error is the source.
    ///
    /// Name: ratified 2026-12-16 (UTC).
    MalformedResets,
    /// The node named more SYS-domain clock and reset steps than [`ClocksAndResets`] holds. There
    /// is no source.
    ///
    /// Name: provisional, minted 2026-12-24 (UTC) by lane/38-discover-d2 from release review
    /// 1332's D2 option A; the crate's names review settles it.
    TooManySteps,
    /// The node named a clock or reset specifier that is not a SYS-domain step. There is no
    /// source.
    ///
    /// Name: provisional, minted 2026-12-24 (UTC) by lane/38-discover-d2 from release review
    /// 1332's D2 option A; the crate's names review settles it.
    UnsupportedSpecifier,
    /// An enabled node's `reg` yields a second region. The hardware has one register window, so
    /// the node is refused rather than mapped at its first region. There is no source.
    ///
    /// Name: provisional, minted 2026-12-24 (UTC) by lane/35-refuse-second-region; considered
    /// `SecondRegisterRegion`, which the ordinal rule refuses, `ExtraRegisterRegion`,
    /// `TooManyRegisterRegions` and `MultipleRegisterWindows`, after `NoRegisterWindow`. A names
    /// review ratifies or renames it.
    MultipleRegisterRegions,
}

impl DiscoverError {
    /// Which case this is.
    ///
    /// # Examples
    ///
    /// ```
    /// use jh7110_watchdog::{DiscoverErrorKind, discover};
    ///
    /// let mut blob = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),
    ///     "/tests/fixtures/jh7110-watchdog-mainline.dtb"))
    /// .to_vec();
    /// let at = blob
    ///     .windows(23)
    ///     .position(|w| w == b"starfive,jh7110-syscrg\0")
    ///     .expect("the fixture names the SYS clock provider");
    /// // Name the always-on clock provider instead, whose clocks are outside the SYS domain.
    /// blob[at..at + 23].copy_from_slice(b"starfive,jh7110-aoncrg\0");
    /// let tree = device_tree_blob::DeviceTreeBlob::from_bytes(&blob).expect("a well-formed blob");
    /// let error = discover(&tree).expect_err("the node cannot be used");
    /// assert_eq!(error.kind(), DiscoverErrorKind::UnsupportedSpecifier);
    /// ```
    ///
    /// Name: ratified 2026-12-16 (UTC).
    #[must_use]
    pub fn kind(&self) -> DiscoverErrorKind {
        match self.cause {
            Cause::Tree(_) => DiscoverErrorKind::UnreadableTree,
            Cause::NoRegisterWindow => DiscoverErrorKind::NoRegisterWindow,
            Cause::MultipleRegisterRegions => DiscoverErrorKind::MultipleRegisterRegions,
            Cause::Clocks(_) => DiscoverErrorKind::MalformedClocks,
            Cause::Resets(_) => DiscoverErrorKind::MalformedResets,
            Cause::TooManySteps => DiscoverErrorKind::TooManySteps,
            Cause::UnsupportedSpecifier => DiscoverErrorKind::UnsupportedSpecifier,
        }
    }
}

impl core::fmt::Display for DiscoverError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self.kind() {
            DiscoverErrorKind::UnreadableTree => {
                "the device tree cannot be read at the watchdog node"
            }
            DiscoverErrorKind::NoRegisterWindow => "the watchdog node has no register window",
            DiscoverErrorKind::MultipleRegisterRegions => {
                "the watchdog node has more than one register region"
            }
            DiscoverErrorKind::MalformedClocks => "the watchdog node's clocks list is malformed",
            DiscoverErrorKind::MalformedResets => "the watchdog node's resets list is malformed",
            DiscoverErrorKind::TooManySteps => {
                "the watchdog node names more SYS-domain steps than are held"
            }
            DiscoverErrorKind::UnsupportedSpecifier => {
                "the watchdog node names a clock or reset specifier that is not a SYS-domain step"
            }
        })
    }
}

impl core::error::Error for DiscoverError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match &self.cause {
            Cause::Tree(error) => Some(error),
            Cause::NoRegisterWindow | Cause::MultipleRegisterRegions => None,
            Cause::Clocks(error) | Cause::Resets(error) => Some(error),
            Cause::TooManySteps | Cause::UnsupportedSpecifier => None,
        }
    }
}

/// Whether a node's `status` leaves it usable: absent, `"okay"` or the older `"ok"`. Any other
/// value, an empty one included, passes the node over.
fn status_is_okay(status: Option<&[u8]>) -> bool {
    match status {
        None => true,
        Some(value) => value == b"okay\0" || value == b"ok\0",
    }
}

/// The cause of a refused `clocks` or `resets` list: a failed pointer handle lookup is the
/// tree's, and any other refusal is the list's own, which `list` wraps.
fn list_cause(
    error: jh7110_clock_and_reset::Error<device_tree_blob::Error>,
    list: fn(jh7110_clock_and_reset::Error<device_tree_blob::Error>) -> Cause,
) -> Cause {
    match error {
        jh7110_clock_and_reset::Error::Lookup { source, .. } => Cause::Tree(source),
        error => list(error),
    }
}

/// **Find the JH7110 watchdog in `tree`**: the first enabled node of the upstream binding, in
/// tree order, then of the vendor's. A node whose `status` is anything but absent, `"okay"` or
/// `"ok"` counts as absent, because firmware that disables or reserves the watchdog owns it, and
/// the search moves to the next node. There is no constant to fall back on, because a watchdog
/// nobody described is not one to arm.
///
/// The three outcomes are kept apart, as a BSD driver's attach keeps them:
///
/// - `Ok(Some(found))`: an enabled node, with its window and its clocks and resets.
/// - `Ok(None)`: no enabled watchdog node exists.
/// - `Err(error)`: an enabled node cannot be used. The search stops, so no later node hides it.
///
/// # Errors
/// - [`DiscoverErrorKind::UnreadableTree`] when the blob is malformed, or the tree does not resolve
///   the node's window or a clock or reset provider's pointer handle.
/// - [`DiscoverErrorKind::NoRegisterWindow`] when an enabled node's `reg` is absent or yields no region.
/// - [`DiscoverErrorKind::MultipleRegisterRegions`] when the node's `reg` yields a second region.
/// - [`DiscoverErrorKind::MalformedClocks`] when the node's `clocks` are not whole specifiers.
/// - [`DiscoverErrorKind::MalformedResets`] when the node's `resets` are not whole specifiers.
/// - [`DiscoverErrorKind::TooManySteps`] when the node names more than four SYS-domain steps.
/// - [`DiscoverErrorKind::UnsupportedSpecifier`] when a specifier is not a SYS-domain step.
/// # Examples
/// ```
/// use jh7110_watchdog::{DiscoverErrorKind, discover};
///
/// let blob = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),
///     "/tests/fixtures/jh7110-watchdog-mainline.dtb"));
/// let tree = device_tree_blob::DeviceTreeBlob::from_bytes(blob).expect("a well-formed blob");
/// match discover(&tree) {
///     Ok(Some(found)) => assert_eq!(found.base_physical_address(), 0x1307_0000),
///     Ok(None) => unreachable!("the tree has a watchdog node"),
///     // A watchdog node that cannot be used: report it, rather than run as if none were there.
///     Err(error) => match error.kind() {
///         DiscoverErrorKind::NoRegisterWindow => panic!("{error}"),
///         _ => panic!("{error}: {:?}", core::error::Error::source(&error)),
///     },
/// }
/// ```
///
/// Name: ratified 2026-12-16 (UTC).
pub fn discover(
    tree: &device_tree_blob::DeviceTreeBlob<'_>,
) -> Result<Option<Discovered>, DiscoverError> {
    let unreadable = |error: device_tree_blob::Error| DiscoverError {
        cause: Cause::Tree(error),
    };
    for compatible in [COMPATIBLE_MAINLINE, COMPATIBLE_VENDOR] {
        for node in tree.compatible_nodes(compatible) {
            if !status_is_okay(node.property(b"status")) {
                continue;
            }
            let mut regions = node.register_regions();
            let Some(region) = regions.next() else {
                return Err(DiscoverError {
                    cause: Cause::NoRegisterWindow,
                });
            };
            let region = region.map_err(unreadable)?;
            if let Some(later) = regions.next() {
                // A malformed later pair is the tree's refusal; a whole second region means the
                // node describes more than the one register window the hardware has.
                return Err(match later {
                    Ok(_) => DiscoverError {
                        cause: Cause::MultipleRegisterRegions,
                    },
                    Err(error) => unreadable(error),
                });
            }
            // The window is written to, so its base is the physical address after every `ranges`
            // above the node, and a node no `ranges` places is refused, not armed at its bus
            // address.
            let window = node.translate_to_root(region).map_err(unreadable)?;
            let lookup = |pointer_handle: u32, name: &[u8]| {
                tree.pointer_handle_property(pointer_handle, name)
            };
            let mut clocks = DeviceProperties::new();
            if let Some(list) = node.property(b"clocks") {
                clocks = clocks.with_clocks(list);
            }
            let mut resets = DeviceProperties::new();
            if let Some(list) = node.property(b"resets") {
                resets = resets.with_resets(list);
            }
            // Each list is walked on its own, clocks first, so a refusal names its list. A list
            // that is not whole specifiers describes no clock or reset this crate could trust,
            // and the node is there, so it is refused rather than passed over.
            let specifiers =
                DeviceSpecifiers::new(clocks, lookup)
                    .map(|specifier| specifier.map_err(|error| list_cause(error, Cause::Clocks)))
                    .chain(DeviceSpecifiers::new(resets, lookup).map(|specifier| {
                        specifier.map_err(|error| list_cause(error, Cause::Resets))
                    }));
            let clocks_and_resets = ClocksAndResets::from_specifiers(specifiers)
                .map_err(|cause| DiscoverError { cause })?;
            return Ok(Some(Discovered {
                base_physical_address: window.start(),
                size_bytes: window.size_bytes(),
                compatible,
                clocks_and_resets,
            }));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;

#[cfg(kani)]
mod verification;
