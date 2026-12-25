# Security policy

A security report here is about shipped code: a way to make the crate corrupt memory it confines,
spend unbounded resources, or verify a property that does not hold. Report through GitHub's
private vulnerability reporting, which this repository has enabled. What you get back is a real
person reading the report, not a triage queue.

Two facts about how this code is written are worth knowing before you read it. Most of it was
written by AI agents working in parallel, with one human reviewing the design and the
outcomes. Every property in the bullet list under "What is proven" in the
[README](README.md#what-is-proven) is a Kani harness in the tree, with a falsification patch that
shows what turns it red. The host tests pin `discover`, `pet_sequence`, `disarm_sequence` and the
register offsets. A report that contradicts a harness is also a bug in the harness, and both
halves are interesting.

## Supported versions

One line: the newest release. The shared workflows fail a call at an older template release, and
 Dependabot keeps the crate's own dependencies weekly, so a fix lands as a version bump you can
take.
