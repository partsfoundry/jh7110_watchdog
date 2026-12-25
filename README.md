# jh7110_watchdog

[![crates.io](https://img.shields.io/crates/v/jh7110_watchdog.svg)](https://crates.io/crates/jh7110_watchdog)
[![docs.rs](https://img.shields.io/docsrs/jh7110_watchdog)](https://docs.rs/jh7110_watchdog)
[![check](https://github.com/partsfoundry/jh7110_watchdog/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/partsfoundry/jh7110_watchdog/actions/workflows/ci.yml?query=branch%3Amain)
[![proofs](https://github.com/partsfoundry/jh7110_watchdog/actions/workflows/proofs.yml/badge.svg?branch=main)](https://github.com/partsfoundry/jh7110_watchdog/actions/workflows/proofs.yml?query=branch%3Amain)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/partsfoundry/jh7110_watchdog#license)
[![minimum Rust version](https://img.shields.io/badge/rust-1.88%2B-blue.svg)](https://github.com/partsfoundry/jh7110_watchdog/blob/main/Cargo.toml)

The logic of the watchdog timer in the StarFive JH7110, the RISC-V system-on-chip of the
VisionFive 2. It holds the register offsets, the arm, pet and disarm sequences, the arithmetic
that turns seconds into a count, and the device-tree query that finds the watchdog and its clocks
and resets. It never maps a register. You map the window and walk each sequence's `Access` values
with volatile loads and stores, in order. The crate is `no_std`, has no `unsafe` code, and its
tests run on the host.

The block follows the register layout of Arm's PrimeCell watchdog module, part `SP805`. It
counts down twice before it resets: the first zero raises an interrupt, and the second resets the
chip. So `load_for` halves the time you ask for. The block ignores a write until `UNLOCK_KEY`
is in the lock register, so each sequence writes the key first and locks the block again last.

## EXAMPLES

```rust
use jh7110_watchdog::{Access, arm_sequence, load_for, reset_after_tenths, CORE_CLOCK_HERTZ};

// A reset 60 seconds after the last pet, at the 24 MHz oscillator.
let load = load_for(60, CORE_CLOCK_HERTZ).expect("60 seconds fits the register");
assert_eq!(reset_after_tenths(load, CORE_CLOCK_HERTZ), 600);

// Walk the arm sequence with volatile loads and stores against a register file in memory.
let mut window = [0u32; 0x1000 / 4];
let base = window.as_mut_ptr();
for access in arm_sequence(load) {
    let (Access::Write { offset, .. } | Access::Set { offset, .. } | Access::Clear { offset, .. }) =
        access;
    // SAFETY: every offset is a multiple of four below `WINDOW_USED_BYTES`, the size of `window`,
    // so `word` is aligned and in bounds, and nothing else uses `window` during the walk.
    unsafe {
        let word = base.add(offset as usize / 4);
        match access {
            Access::Write { value, .. } => word.write_volatile(value),
            Access::Set { mask, .. } => word.write_volatile(word.read_volatile() | mask),
            Access::Clear { mask, .. } => word.write_volatile(word.read_volatile() & !mask),
        }
    }
}
assert_eq!(window[jh7110_watchdog::RELOAD_COUNT_REGISTER as usize / 4], load);
assert_eq!(window[jh7110_watchdog::CONTROL_REGISTER as usize / 4], 0b11);
```

`discover` reads a flattened device tree with
[`device_tree_blob`](https://crates.io/crates/device_tree_blob) and answers the window's physical
base and size, the binding that matched, and the node's clocks and resets as steps for
[`jh7110_clock_and_reset`](https://crates.io/crates/jh7110_clock_and_reset). It tries the mainline
binding `starfive,jh7110-wdt` first, then the vendor's `starfive,dskit-wdt`. A tree that names
neither answers `Ok(None)`, and there is no fixed address to fall back on. It passes over a node
whose `status` is anything but absent, `okay` or `ok`, so a watchdog the firmware disabled or
reserved is never armed. It refuses a node that is there but unusable with a `DiscoverError` whose
`kind()` names the cause. The cause is a tree it fails to read at the node, a `reg` that is absent
or yields no region, one that gives a second register window, or `clocks` or `resets` that are not
whole specifiers. It also refuses a node with more steps of the system (SYS) domain than the four
`ClocksAndResets` holds, or a specifier that is not a SYS-domain step, with the same error. The
error that read the tree or the list is its `source()`; a refusal with no underlying error has
none.

The hardware order is: map the register windows, enable the node's clocks and release its resets
from its plan, then touch the watchdog window. Carry out the plan with
`jh7110_clock_and_reset::bring_up`, which takes a `RegisterAccess` window and walks
`found.clocks_and_resets().plan()` in order. The counter runs only while `CONTROL_ENABLE` is on,
so the clock and reset steps come before any measurement or arm. This example goes from a device
tree to a mapped, armed watchdog:

```rust
use jh7110_clock_and_reset::{
    bring_up, RegisterAccess, System, SYSTEM, SYSTEM_BASE_PHYSICAL_ADDRESS,
};
use jh7110_watchdog::{Access, CORE_CLOCK_HERTZ, arm_sequence, discover, load_for};

/// A mapped register window. Whoever makes one promises that the pointer is aligned to four bytes
/// and maps every register the walk names, as device memory, for as long as the value lives.
struct Window(*mut u32);
impl RegisterAccess<System> for Window {
    fn read(&mut self, offset: u32) -> u32 {
        // SAFETY: the maker of this `Window` promised that `offset` is mapped and aligned.
        unsafe { self.0.add(offset as usize / 4).read_volatile() }
    }
    fn write(&mut self, offset: u32, value: u32) {
        // SAFETY: as in `read`.
        unsafe { self.0.add(offset as usize / 4).write_volatile(value) }
    }
}

/// Arms the watchdog that the device tree `blob` names.
///
/// # Safety
///
/// `map` answers a pointer that keeps `Window`'s promise for the physical address it is given, and
/// nothing else uses either window during the call.
unsafe fn arm(blob: &[u8], map: impl Fn(u64) -> *mut u32) {
    let tree = device_tree_blob::DeviceTreeBlob::from_bytes(blob).expect("a well-formed tree");
    let found = discover(&tree).expect("a usable node").expect("a watchdog node");
    // Bring up the node's clocks and resets before touching the watchdog window.
    let mut system = Window(map(SYSTEM_BASE_PHYSICAL_ADDRESS));
    bring_up(&SYSTEM, found.clocks_and_resets().plan(), &mut system, 1000)
        .expect("the watchdog's clocks came up");
    let mut watchdog = Window(map(found.base_physical_address()));
    // To check the counter's rate first, as described below, arm with `u32::MAX` here and
    // measure.
    let load = load_for(60, CORE_CLOCK_HERTZ).expect("60 seconds fits the register");
    for access in arm_sequence(load) {
        match access {
            Access::Write { offset, value } => watchdog.write(offset, value),
            Access::Set { offset, mask } => {
                let word = watchdog.read(offset);
                watchdog.write(offset, word | mask);
            }
            Access::Clear { offset, mask } => {
                let word = watchdog.read(offset);
                watchdog.write(offset, word & !mask);
            }
        }
    }
}
```

With the clocks and resets up, check the counter's rate before arming for the intended timeout.
Arm with a long count first (for example `u32::MAX`), then read `REMAINING_COUNT_REGISTER` twice
while a timer you trust measures the elapsed time. Pass the two readings, the timer's elapsed
ticks and its rate to `measured_hertz`, and go on only when
`rate_agrees(measured, CORE_CLOCK_HERTZ)` is true. If it refuses, walk `disarm_sequence` and do
not arm the intended timeout: the counter may still lack its clock, sit on another parent, or run
at another rate. On an unarmed watchdog the counter does not fall, so `measured_hertz` returns
zero and `rate_agrees` refuses.

```rust
use jh7110_watchdog::{
    measured_hertz, rate_agrees, CORE_CLOCK_HERTZ, REMAINING_COUNT_REGISTER,
};

/// Whether the armed counter runs at `CORE_CLOCK_HERTZ`. `wait` returns after a fraction of a
/// second and answers the ticks a trusted timer of `timer_hertz` advanced meanwhile.
///
/// # Safety
///
/// `window` is the watchdog's mapped window, aligned to four bytes.
unsafe fn clock_agrees(window: *const u32, wait: impl FnOnce() -> u64, timer_hertz: u64) -> bool {
    // SAFETY: the caller promised the window, and the register is inside it.
    let count = || unsafe {
        window.add(REMAINING_COUNT_REGISTER as usize / 4).read_volatile()
    };
    let before = count();
    let elapsed = wait();
    let after = count();
    rate_agrees(measured_hertz(before, after, elapsed, timer_hertz), CORE_CLOCK_HERTZ)
}
```

## What is proven

Kani harnesses (`cargo kani`, stock Kani) prove, each with a falsification patch under
`falsifications/` that makes it fail at its own assertion or at one of Kani's overflow checks,
that:

- every count `load_for` answers is not zero, and its two countdowns together fill the ticks asked
  for, never past them and at most one tick short;
- the longest reset `maximum_reset_after_seconds` names is always a time `load_for` accepts;
- a measured rate never overflows, and it is zero when the second reading is at or above the
  first;
- the rate `load_for` computes a count for always agrees with itself, and from 20 hertz up a halted
  counter never agrees with a running one;
- arming unlocks first and locks last, writes the count to `RELOAD_COUNT_REGISTER`, and
  starts the counter only after that write;
- each refusal from `load_for` names its own cause: `Zero` exactly when the ticks fit 64 bits and
  halve to zero, and `TooLarge` exactly when they overflow 64 bits or halve past the 32-bit
  register.

The host tests pin the register layout, each sequence, the timing arithmetic, and discovery over
the five device trees in `tests/fixtures`.

## Build, test and prove

You need `git` and a Rust toolchain installed with [rustup](https://rustup.rs), at or above the
minimum version at the foot of this page. Install rustup with its shell script, then restart your
shell so `cargo` is on your path:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

`cargo test` links host binaries, so it also needs a C linker such as `cc`, which rustup does not
install. On Debian or Ubuntu, install `build-essential`; on other Linux distributions, install
`gcc` or that distribution's development-tools package; on macOS, run `xcode-select --install`:

```sh
sudo apt-get install build-essential
```

Get the source and build from its top directory:

```sh
git clone https://github.com/partsfoundry/jh7110_watchdog
cd jh7110_watchdog
cargo build
cargo test
rustup target add riscv64imac-unknown-none-elf aarch64-unknown-none-softfloat x86_64-unknown-none
cargo build --lib --target riscv64imac-unknown-none-elf
cargo build --lib --target aarch64-unknown-none-softfloat
cargo build --lib --target x86_64-unknown-none
```

The crate has no features, so a plain `cargo test` runs every test. CI runs the three bare-metal
builds.

### Running the proofs

The proofs need Kani, which `rustup` does not install. Run `cargo install --locked
kani-verifier --version 0.68.0`, then `cargo kani setup`. Setup downloads a model checker and the
nightly toolchain Kani builds with, so both need network access. CI uses version 0.68.0. Then run
every harness:

```sh
cargo kani
```

The six harnesses take about a minute and a half and peak under 200 megabytes of memory, as
`/usr/bin/time -v cargo kani` measured on an x86_64 Linux host. To run one harness, give its full
path, because `--exact` refuses a bare name:

```sh
cargo kani --harness verification::a_refused_count_names_its_cause --exact
```

A passing run prints lines that look alarming and mean nothing:

- A warning, `warning: use of an unstable feature`, for the `#![feature(register_tool)]` that Kani
  adds to the crate.
- A warning, `warning: Found the following unsupported constructs:`, which lists `caller_location
  (1)` and `foreign function (1)`. It adds that verification fails if one is reachable, and none
  is.
- About 180 checks whose description begins `dereference failure: ...`, in this crate, its
  harnesses and Rust's `core`, with `Status: SUCCESS`: pointer checks that hold.
- A check that reads `Status: UNREACHABLE`, in Rust's `core::fmt` rather than this crate's library
  code: a path Kani proved cannot run.
- Lines that read `aborting path on assume(false)`, paths Kani discards on purpose, for example
  where a harness assumes a condition.
- A check whose description reads `internal error: entered unreachable code`, in Kani's own
  library, with `Status: SUCCESS`.

The answer is the last line, `Complete - 6 successfully verified harnesses, 0 failures, 6 total.`,
and `cargo kani` exits 0.

### Running one falsification patch

Each file in `falsifications/` applies a small defect that turns its harness red. Apply one from
the top directory of a git checkout and confirm the proof fails. Then revert it:

```sh
git apply -p1 falsifications/verification.a_refused_count_names_its_cause.patch
cargo kani --harness verification::a_refused_count_names_its_cause --exact
git apply -R -p1 falsifications/verification.a_refused_count_names_its_cause.patch
```

The failing run prints `VERIFICATION:- FAILED` and ends with `Complete - 0 successfully verified
harnesses, 1 failures, 1 total.`, and `cargo kani` exits 1.

### Fuzzing

The fuzz target `jh7110_watchdog_discover` runs `discover` over arbitrary bytes and checks that an
accepted node names one of the two bindings and holds at most four steps, and that a refusal says
why. It needs a nightly toolchain and cargo-fuzz (`cargo install --locked cargo-fuzz`). The
repository tracks the five fixture device-tree blobs as seed inputs in
`fuzz/seeds/jh7110_watchdog_discover`; rebuild one from its `tests/fixtures/*.dts` source with
`dtc -I dts -O dtb`, as the fixture's header says. A run writes the new inputs it finds into the
first directory on its command line, so give it a scratch directory first and the seeds second.
Bound the run with libFuzzer's `-max_total_time`, in seconds:

```sh
mkdir -p "${TMPDIR:-/tmp}/jh7110_watchdog"
cargo +nightly fuzz run jh7110_watchdog_discover "${TMPDIR:-/tmp}/jh7110_watchdog" fuzz/seeds/jh7110_watchdog_discover -- -max_total_time=60
```

A crash input lands in `fuzz/artifacts/`, which git ignores, and the run prints its path. The
weekly `fuzz` workflow runs the same target.

### Depending on it

crates.io holds 0.1.0, which carries the older names `LOAD`, `VALUE`, `WDOGMIS`, `CONTROL`,
`INTERRUPT_CLEAR`, `LOCK`, `WINDOW_USED` and `Discovered::base`, and the fields
`ClocksAndResets::skipped` and `ClocksAndResets::truncated`, which 0.2.0 removes. Its offsets are
`usize` where 0.2.0 has `u32`, and its `Discovered` has public fields where 0.2.0 has accessors.
Until 0.2.0 publishes, depend on the pre-release tag from git, with the two companion crates:

```toml
[dependencies]
jh7110_watchdog = { git = "https://github.com/partsfoundry/jh7110_watchdog", tag = "v0.2.0-pre.1" }
device_tree_blob = "0.2.0"
jh7110_clock_and_reset = "0.1.0"
```

The 0.2.0 release restores the plain `jh7110_watchdog = "0.2"` line. The two companion crates,
[`device_tree_blob`](https://crates.io/crates/device_tree_blob) and
[`jh7110_clock_and_reset`](https://crates.io/crates/jh7110_clock_and_reset), come from crates.io,
so the first build needs network access. Calling `discover` takes a
`device_tree_blob::DeviceTreeBlob`; naming `Step` needs `jh7110_clock_and_reset` as a direct
dependency.

## Sources

- NetBSD's `sys/arch/riscv/starfive/jh7110_wdt.c` (revision 1.2) for the offsets, the control bits
  and the three sequences: <https://github.com/NetBSD/src/blob/e1ebb11135686f6847fad4ebdc79138734919dea/sys/arch/riscv/starfive/jh7110_wdt.c>.
- Arm's `SP805` technical reference manual, document `DDI 0270`, for what each register does:
  <https://developer.arm.com/documentation/ddi0270/latest/>.
- NetBSD's `sys/arch/riscv/starfive/jh7110_clkc.c` (revision 1.8) for the core clock's parent and
  the clock numbers: <https://github.com/NetBSD/src/blob/f8eb5459e242a34e809f4a8ed7b3e29880c767e5/sys/arch/riscv/starfive/jh7110_clkc.c>.
- The JH7110 technical reference manual for the clock's rate and the reset numbers:
  <https://doc-en.rvspace.org/JH7110/TRM/index.html>.
- StarFive's U-Boot `jh7110.dtsi` for the vendor binding:
  <https://github.com/starfive-tech/u-boot/blob/c4c67bb66ae6f41c98537d18cf5c3abc8b97b8e4/arch/riscv/dts/jh7110.dtsi>.

## BUGS

- It has run on one board, netbooted only. A reset back into a boot from the memory card is
  unseen. QEMU has no model of this block, so only a board tests the reset.
- The sources name no reset-cause register, so a second boot cannot tell that the watchdog ended
  the first.
- `CORE_CLOCK_HERTZ` is the clock tree's rate as the sources give it, not a reading; `rate_agrees`
  checks it against a measurement.
- A pet has run on hardware only with the count near full. Clearing a pending first expiry is
  unseen; it relies on `SP805` reloading the count when a write clears the interrupt.
- `discover` trusts the parent bus's cell counts. Wrong counts that still give one region, such as
  three address cells and one size cell, give a wrong `base_physical_address`.

## How it differs from what a stranger would reach for

`arm-sp805` 0.3.0 drives Arm's `SP805`, the part whose register layout this block follows. It is a
driver: its `Watchdog` owns the mapped registers through a pointer the caller makes with `unsafe`.
It takes a raw load count, so the caller turns seconds into one, and it does not find the device.
Its three operations also write different registers:

- To arm, it writes the count, clears the interrupt and writes the whole control word, with the
  timer still running if firmware started it. `arm_sequence` first clears the enable bit, then sets
  the reset bit, clears the interrupt, writes the count and sets the enable bit last.
- To pet, it writes the count and leaves a pending first expiry pending, so the next zero resets.
  `pet_sequence` clears the interrupt, which also reloads the count, and never writes the count.
- To disarm, it writes zero to the control word. `disarm_sequence` clears the enable bit alone.

No crate on crates.io turns a duration into this block's count or finds the block in a device tree.
For those, what a reader reaches for instead is a kernel.

Linux drives the same registers in `drivers/watchdog/starfive-wdt.c`, with the unlock key, the
control bits and the count inline in code that maps the window. The sources this crate read,
NetBSD's `jh7110_wdt.c` (commit `e1ebb1113568`) and Arm's `SP805` technical reference
manual, sit under Sources above.

What this crate adds is those decisions as values a test calls. `arm_sequence`, `pet_sequence` and
`disarm_sequence` yield every write, set and clear in the order the lock requires. `load_for` and
`reset_after_tenths` halve a duration because the block counts down twice before it resets, and
`discover` answers the window, its clocks and its resets from a flattened device tree. It maps
nothing, and it keeps no timer of its own.
[`docs/compared-crates.toml`](https://github.com/partsfoundry/jh7110_watchdog/blob/main/docs/compared-crates.toml)
records the version of `arm-sp805` and of `jh7110_wdt.c`, and the day each was read.

## Minimum Rust version

Rust 1.88. To check it:

```sh
rustup toolchain install 1.88 --profile minimal
rustup target add --toolchain 1.88 riscv64imac-unknown-none-elf
cargo +1.88 test
cargo +1.88 build --lib --target riscv64imac-unknown-none-elf
```

The proofs use Kani's own toolchain, not this one.

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License,
Version 2.0 (`LICENSE-APACHE`), at your option.
