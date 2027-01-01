# Contributing

Issues first: the bug report and feature request forms are the front door, and blank issues are
off so a report lands in a shape somebody can act on. Changes go through pull requests; the
shared workflows are the gate, and a red job names its own fix.

## Running the gates locally

Run these commands from the top directory of a checkout, with the toolchain and three bare-metal
targets from the README, `cargo-deny` and Kani installed:

```sh
cargo fmt --all -- --check
cargo fmt --all --manifest-path fuzz/Cargo.toml -- --check
cargo clippy --all-targets -- -D warnings
for target in aarch64-unknown-none-softfloat riscv64imac-unknown-none-elf x86_64-unknown-none; do
    cargo clippy --target "$target" --lib --bins -- -D warnings
done
cargo test
cargo deny --config deny.toml --all-features check advisories bans licenses sources
cargo kani
```

The shared helper `helpers/falsify.py` in
[partsfoundry/crate-workflows](https://github.com/partsfoundry/crate-workflows) checks and replays
every falsification patch. Clone that repository beside the crate and run these from the crate's
top directory:

```sh
python3 ../crate-workflows/helpers/falsify.py --manifest-path Cargo.toml --check
python3 ../crate-workflows/helpers/falsify.py --manifest-path Cargo.toml
```

The helper needs a Linux host. The container that the `Dockerfile` in that repository builds can
run `--check`, but it has no Rust toolchain or Kani: install both in it before a replay or a
recording. Mount the folder that holds both checkouts.

The shared workflows also run prose, naming and link checks; a red job names the helper and the
fix.

## Disclosure

This project's code is written by AI agents working in parallel, with one human reviewing the
design and the outcomes. That is disclosed rather than hidden, and it is the standing rule for
anything that lands here. Outside contributions
are welcome and reviewed the same way as agent-written ones: by what the diff does and what the
proofs say. A pull request written by an agent opens by saying so, in its first line, because the
account that pushes it is the maintainer's. A person outside the project who submits a change may use any tools they like
and does not need to say which.

## What the gates will ask of a change

- The crate stays `no_std`-friendly, dual licensed `MIT OR Apache-2.0`, and free of vocabulary
  from any other tree (the `standalone` job reads for it).
- A proof harness carries a falsification patch under `falsifications/`, or a reason of at least
  200 characters that it cannot. The harness's doc comment names the patch on a
  `Falsification: replayable` line, or gives the reason on a `Falsification: unfalsifiable` line.
- A dependency new to the graph holds the pull request until a maintainer approves it, and so does a
  breaking change against the last release. The hold check stays red until the maintainer clears
  the hold.
- Standing approval: `libfuzzer-sys` 0.4 is approved in advance as a dependency of the unpublished
  `fuzz/` crate (the cargo-fuzz layout) of any crate repository of this organization, and nowhere
  else, and so is that crate's path dependency on the crate it tests. A crate's own `Cargo.toml`
  never gets it. The labeler skips both only in a `fuzz/Cargo.toml` whose package sets
  `publish = false` and `[package.metadata] cargo-fuzz = true`, for `libfuzzer-sys` from crates.io at a
  requirement inside 0.4 and a path dependency on `..` named as that crate; any other dependency
  there holds the pull request like the rest. Its license, `(MIT OR Apache-2.0) AND` the
  National Center for Supercomputing Applications (NCSA) license, needs no `deny.toml` exception
  while `fuzz/` is a workspace of its own, because the supply-chain job reads the crate's manifest only.

## Recording a falsification patch

A patch is recorded rather than typed. Its prose header holds one
`Region: <hunk> <path> <item> sha256:<digest>` line for each hunk. `<path>` is the crate-relative
file the hunk changes. `<item>` is the innermost function or other item holding its first removed
line. It is `-` when the recorder finds none. `<digest>` is the SHA-256 digest of the hunk's
pre-image: its context and removed lines, in file order, each ending in a newline. The check finds
that region inside the item. A hunk that moved whole passes, and one whose text changed fails.

To write or refresh a patch, make the weakening in the source, save `git diff` to a file, and
revert the source with `git apply -R <diff-file>`: the recorder reads the unweakened source. Run it
from the crate's top directory, with that repository cloned beside it:

```sh
python3 ../crate-workflows/helpers/falsify.py --manifest-path Cargo.toml \
    --record verification::a_refused_count_names_its_cause \
    --weakening <diff-file>
```

`--record` writes the `Region:` line, repairs the hunk line numbers, confirms the patch applies,
and replays the harness to confirm it fails. With the patch already stored at the path its
harness names, omit `--weakening`. To write a record that names a list of patches, add `--write
<path>`. To start a new patch, first name its path on the harness's `Falsification:` line. Then
write above its `Region:` line what the defect is and which check it should fail.

## Git hooks

The repository keeps optional hooks in `.githooks/`. Enable them in your checkout with:

    git config core.hooksPath .githooks

Turn them off again with `git config --unset core.hooksPath`.

With them enabled, `commit-msg` requires a `Co-Authored-By:` trailer with a non-empty value on a
commit made from a shell where `CLAUDECODE=1`, `OPENCODE=1` or `HERMES_SESSION_ID` is set, and
leaves a commit with none of them set untouched; a merge commit is exempt. The `pre-commit`,
`pre-merge-commit` and `pre-push` hooks refuse a commit, merge or push in a worktree whose open pull
request names another lane owner than the worktree's `lane.owner`; they allow where `lane.owner` is
unset, as in a contributor's checkout. The hooks run only in your local checkout, and no pull
request check depends on them.
