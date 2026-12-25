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
use jh7110_watchdog::{arm_sequence, load_for, reset_after_tenths, Access, CORE_CLOCK_HERTZ};

// A reset 60 seconds after the last pet, at the 24 MHz oscillator.
let load = load_for(60, CORE_CLOCK_HERTZ).expect("60 seconds fits the register");
assert_eq!(reset_after_tenths(load, CORE_CLOCK_HERTZ), 600);

// Walk the arm sequence against a register file in memory.
let mut window = [0u32; 0x1000 / 4];
for access in arm_sequence(load) {
    match access {
        Access::Write { offset, value } => window[offset as usize / 4] = value,
        Access::Set { offset, mask } => window[offset as usize / 4] |= mask,
        Access::Clear { offset, mask } => window[offset as usize / 4] &= !mask,
    }
}
assert_eq!(window[jh7110_watchdog::RELOAD_COUNT_REGISTER as usize / 4], load);
assert_eq!(window[jh7110_watchdog::CONTROL_REGISTER as usize / 4], 0b11);
```

`discover` reads a flattened device tree with `device_tree_blob` and answers the window's physical
base and size, the binding that matched, and the node's clocks and resets as steps for
`jh7110_clock_and_reset`. It tries the mainline binding `starfive,jh7110-wdt` first, then the
vendor's `starfive,dskit-wdt`. A tree that names neither answers `Ok(None)`, and there is no fixed
address to fall back on. It passes over a node whose `status` is anything but absent, `okay` or
`ok`, so a watchdog the firmware disabled or reserved is never armed. It refuses a node that is
there but unusable with a `DiscoverError` whose `kind()` names the cause. The cause is a tree it
fails to read at the node, a `reg` that is absent or yields no region, one that gives a second
register window, or `clocks` or `resets` that are not whole specifiers. It also refuses a node
with more steps of the system (SYS) domain than the four `ClocksAndResets` holds, or a specifier
that is not a SYS-domain step, with the same error. The error that read the tree or the list is its
`source()`; a refusal with no underlying error has none.

Before arming, a caller can check the clock. Read the count twice against a timer it trusts, pass
the readings to `measured_hertz`, and refuse to arm unless `rate_agrees` with `CORE_CLOCK_HERTZ`.

## What is proven

Kani harnesses (`cargo kani`, stock Kani) prove, each with a falsification patch under
`falsifications/` that makes it fail at its own assertion, that:

- every count `load_for` answers is not zero, and its two countdowns together fill the ticks asked
  for, never past them and at most one tick short;
- the longest reset `maximum_reset_after_seconds` names is always a time `load_for` accepts;
- a measured rate never overflows, and a counter that stood still or reloaded measures zero;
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
minimum version at the foot of this page. `cargo test` links host binaries, so it also needs a C
linker such as `cc`, which rustup does not install; on Debian or Ubuntu, the `build-essential`
package gives one. Get the source and build from its top directory:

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

The six harnesses take about a minute and peak under 200 megabytes of memory, as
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
- A check that reads `Status: UNREACHABLE`, in the library code under the harness: a path Kani
  proved cannot run.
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
git checkout -- src
```

The failing run prints `VERIFICATION:- FAILED` and ends with `Complete - 0 successfully verified
harnesses, 1 failures, 1 total.`, and `cargo kani` exits 1.

### Depending on it

crates.io holds 0.1.0, which carries the older names `LOAD`, `VALUE`, `WDOGMIS`, `CONTROL`,
`INTERRUPT_CLEAR`, `LOCK`, `WINDOW_USED` and `Discovered::base`, and the fields
`ClocksAndResets::skipped` and `ClocksAndResets::truncated`, which 0.2.0 removes. Its offsets are
`usize` where 0.2.0 has `u32`, and its `Discovered` has public fields where 0.2.0 has accessors.
Until 0.2.0 publishes, depend on the pre-release tag from git:

```toml
[dependencies]
jh7110_watchdog = { git = "https://github.com/partsfoundry/jh7110_watchdog", tag = "v0.2.0-pre.1" }
```

The 0.2.0 release restores the plain `jh7110_watchdog = "0.2"` line. The build fetches the
crate's two dependencies, `device_tree_blob` and `jh7110_clock_and_reset`, from crates.io, so the
first build needs network access.

## Sources

- NetBSD's `sys/arch/riscv/starfive/jh7110_wdt.c` (revision 1.2) for the offsets, the control bits
  and the three sequences.
- Arm's `SP805` technical reference manual, document `DDI 0270`, for what each register does.
- NetBSD's `sys/arch/riscv/starfive/jh7110_clkc.c` (revision 1.8) for the core clock's parent and
  the clock numbers.
- The JH7110 technical reference manual for the clock's rate and the reset numbers.
- StarFive's U-Boot `jh7110.dtsi` for the vendor binding.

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
