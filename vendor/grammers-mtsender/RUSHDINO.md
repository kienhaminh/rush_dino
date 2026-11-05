# Outbound-only sender patch

Source: `grammers-mtsender` 0.11.0 from crates.io, MIT OR Apache-2.0.
Upstream commit: `15b7afa46a9c6853aa9d8efc9d70a0f46b1781c3`.
Original license texts are included alongside this file.

RushDino retains Bot API polling as the sole inbound consumer. The sole functional
patch wraps the `help.getConfig` inside sender initialization in
`invokeWithoutUpdates`, including initialization after reconnect. RushDino also
wraps every application RPC and does not start an MTProto update receiver.
Upstream convenience authorization methods subscribe to updates and must not be
used in this adapter. See ADR 0092 and https://core.telegram.org/method/invokeWithoutUpdates.

Remove this patch when upstream offers an outbound-only initialization option.
Cargo metadata omits upstream test targets/dev dependencies from the packaged
source copy; no upstream test suite is represented as RushDino verification.
