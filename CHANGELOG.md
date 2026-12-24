# Changelog

Dates are UTC. One line per release, what changed and why, so a reader of the diff has the
sentence beside it.

## 0.2.0-pre.1

- Breaking: five names change, and each one now says what the item is.
  `LOAD` is now `RELOAD_COUNT`, which keeps the reload it performs.
  `VALUE` is now `REMAINING_COUNT`, because the register counts down.
  `WDOGMIS` is now `MASKED_INTERRUPT_STATUS`, which drops the `WDOG` prefix like its siblings.
  `WINDOW_USED` is now `WINDOW_USED_BYTES`, which carries its unit.
  `Discovered::base` is now `base_physical_address`, because it is a physical address.
  Each old register spelling stays reachable as a `#[doc(alias)]`.
- Breaking: `discover` takes the `DeviceTreeBlob` of `device_tree_blob` 0.2.0, and an error's
  `source()` holds that version's `Error`. A caller moves its own `device_tree_blob` requirement to
  0.2.0.
- `discover` refuses a node whose `reg` yields more than one region, with the new
  `DiscoverErrorKind::MultipleRegisterRegions` variant. 0.1.0 refused such a node as
  `UnreadableTree`.
- Breaking: `discover` refuses a node naming more clock and reset steps of the system (SYS) domain
  than `ClocksAndResets` holds, with `DiscoverErrorKind::TooManySteps`. It also refuses a specifier
  that is not a SYS-domain step, with `DiscoverErrorKind::UnsupportedSpecifier`. `ClocksAndResets`
  loses its `truncated` and `skipped` fields, because no such node answers `Ok`. Both variant names
  remain provisional until the crate's names review.

## 0.1.0 (2026-12-15)

- `discover` returns its own `DiscoverError` in place of `device_tree_blob::Error`, so the device
  tree crate's next breaking release does not change this crate's interface. A watchdog node with no
  `reg` or with malformed `clocks` or `resets` is refused rather than passed over, so `Ok(None)`
  means only that no enabled watchdog node exists. `kind()` names one of four causes: an unreadable
  tree, no register window, malformed clocks or malformed resets. The error of the crate that read
  the tree or the list is the refusal's `source()`.

## 0.1.0-pre.1

- First version.

## BUGS

- The template's lag check guards the CI pin, not this file; a change that matters to a user of
  the crate belongs in a release line here.
