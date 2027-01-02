# Baggage

[![crates.io](https://img.shields.io/crates/v/baggage.svg)](https://crates.io/crates/baggage)
[![Documentation](https://docs.rs/baggage/badge.svg)](https://docs.rs/baggage)
[![CI](https://github.com/monotelemetry/baggage/actions/workflows/ci.yml/badge.svg)](https://github.com/monotelemetry/baggage/actions/workflows/ci.yml)

Carry request-scoped key-value pairs through Rust code and across services with [W3C Baggage](https://www.w3.org/TR/baggage/). The crate uses only the standard library by default. It works with or without distributed tracing.

## Getting started

```shell
cargo add baggage
```

```rust
use baggage::Baggage;
use baggage::HeaderError;

fn main() -> Result<(), HeaderError> {
    let request = Baggage::from_iter([("request_id", "r-42")]);
    let header = request.with("queue", "image jobs").to_header()?;
    assert_eq!(header, "request_id=r-42,queue=image%20jobs");
    Ok(())
}
```

Enable the optional `serde` feature to serialize and deserialize string key-value maps without wire properties.

See the [design](DESIGN.md) for typed local fields, task and service boundaries, and how to select separate fields for logs, spans and outgoing requests.

## Scoped bindings

Enable the `scopes` feature and use the same versions of `baggage` and `scopes` across the application. To add an ID while keeping the current fields, use `let bag = Baggage::current().unwrap_or_default().with("request_id", "r-42");`.

- In synchronous code, use `let _guard = scopes::Scope::bind(bag);` and drop the guard before awaiting.
- In async code, import `scopes::ScopedExt` and use `work().bind(bag).await`. Each poll uses the supplied Baggage and inherits the caller's other bindings.
- To keep the binding in a new scope, use `let request = scope.with(bag);` and borrow the snapshot with `Baggage::from_scope(&request)`.
- To hide inherited baggage for one task, use `work().bind(Baggage::UNSET).await`. Other bindings stay active.

`Baggage::current()` and `Baggage::from_scope(&scope)` return `None` when baggage is absent or hidden and `Some` with an empty snapshot when `Baggage::new()` is bound.

For custom transports, use [`propagation::Protocols`](https://github.com/monotelemetry/propagation) to receive and inject headers.

## HTTP headers

Read a single field with `Baggage::from_header(value)?` or pass repeated fields in order to `Baggage::extract(values)?`. Both accept strings or raw bytes. Use `bag.to_header()?` to encode a field for the next request. Omit the field if the result is empty.

- Keys are case-sensitive. The last valid value and its properties replace earlier occurrences without changing the key's position.
- Incoming fields share a budget of 64 members and 8192 bytes, including separators. Exceeding either limit returns a `HeaderError` for the entire input. Malformed members count toward the budget and are skipped individually.
- Local strings are unrestricted. Encoding validates member and property names as HTTP tokens and percent-encodes values. Invalid keys and over-budget snapshots return a `HeaderError`, so the caller can select what to send.
- Treat incoming fields as untrusted. Check both values and properties before logging or forwarding them. `retain` and `extend_from` keep each selected member's properties. Use `insert` or `with` to replace a value and clear its metadata.

## Examples

- [Propagation](examples/src/propagation.rs) carries a job ID to another thread and forwards selected fields.
- [Logforth](examples/src/logforth.rs) borrows fields from the request snapshot when the logger visits its context.
- [Fastrace](examples/src/fastrace.rs) copies string pairs into a span when recording is enabled.

Iterate over `&Baggage` to borrow string pairs. Use `properties(key)` to inspect wire metadata and `extend_from(&other)` to preserve it when merging snapshots.

## Development

The minimum supported Rust version is 1.91.0. Run `cargo x check` and `cargo x test` for the workspace. Run `cargo x lint` with nightly Rust, rustfmt and Clippy installed. Use `cargo x bench` to measure fixed workloads for span attachment and header propagation. See the [changelog](CHANGELOG.md) for release history.

## License

Copyright 2026 MonoTelemetry Developers

Licensed under the [Apache License, Version 2.0](LICENSE).
