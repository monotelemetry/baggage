# Baggage

Read the [crate design](DESIGN.md) for this standalone library's contract. Keep this crate focused on snapshots and the W3C Baggage codec. Keep shared scope bindings behind the optional `propagation` feature. Leave transport I/O and decisions about which fields to accept, record or forward to callers. Test values and their wire properties separately.

For Rust changes, run `cargo x check`, `cargo x lint` and `cargo x test`. Exercise public behavior in `tests-integration`. Check the published crate with `cargo package --locked --package baggage`.
