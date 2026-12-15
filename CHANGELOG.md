# Changelog

Dates are UTC. One line per release, what changed and why, so a reader of the diff has the
sentence beside it.

## Unreleased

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
