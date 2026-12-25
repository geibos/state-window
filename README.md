# state-window

[![Rust 1.85+](https://img.shields.io/badge/Rust-1.85%2B-fab387?logo=rust&logoColor=white&labelColor=313244)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-a6e3a1?labelColor=313244)](#license)
[![crates.io](https://img.shields.io/crates/v/state-window?color=cba6f7&labelColor=313244)](https://crates.io/crates/state-window)
[![docs.rs](https://img.shields.io/docsrs/state-window?label=docs.rs&color=89dceb&labelColor=313244)](https://docs.rs/state-window)
[![easy-peasy-rust](https://img.shields.io/badge/style-easy--peasy-fecc02.svg)](https://github.com/skatromb/easy-peasy-rust)

How much of the last minute did a worker spend waiting for the network?
Record transitions instead of sampling the worker on a timer. Get a duration and a fraction for each state, even if the worker hasn't changed state for hours.

No runtime dependencies, background tasks, or implicit clock reads.

## Installation

```sh
cargo add state-window
```

## Example

A worker starts at 0 s, waits for the network at 65 s, pauses at 75 s and resumes work at 85 s. At 100 s the last minute starts **inside** the first stretch of work.

```text
        last minute                                         now
        40s                      65s       75s       85s    100s
         |------ work: 25 s ------| net: 10 | paused  | work: 15 |
```

```rust
use state_window::StateWindow;
use std::time::{Duration, Instant};

let start = Instant::now();
let at = |seconds| start + Duration::from_secs(seconds);
let mut worker = StateWindow::new(
    ["work", "network"],
    Duration::from_secs(60),
    Duration::from_millis(50),
)?;

worker.enter(start, "work")?;
worker.enter(at(65), "network")?;
worker.pause(at(75))?;
worker.enter(at(85), "work")?;

let view = worker.snapshot(at(100))?;
assert_eq!(view.observed(), Duration::from_secs(50));
assert_eq!(view.duration("network"), Some(Duration::from_secs(10)));
assert_eq!(view.ratio("work"), Some(0.8)); // 40 / 50, not 40 / 60
assert_eq!(view.uncertainty(), Duration::ZERO);
# Ok::<(), state_window::WindowError>(())
```

## Semantics

- Use one window per subject. Only one state can be active. Register a small, fixed set of distinct `Copy + Eq` states, such as a `Copy` enum or string literals.
- Start paused. `enter` changes state or resumes accounting. `pause` excludes time from the denominator, but old observations still age out.
- Use nondecreasing `Instant`s from the same clock, including for snapshots. At the same timestamp the last transition wins. Rejected calls leave the window unchanged.
- A snapshot includes the open interval and owns its counters. `iter()` visits states in registration order. An unused state has zero duration. Unknown states return `None` on lookup. Ratios are `None` when observed time is zero.

## Accuracy and memory

The window keeps cumulative durations at transitions and retains the checkpoint immediately before the cutoff. Frequent reads never add checkpoints. After 64 checkpoints, the window can merge nearby transitions if their combined span fits the resolution. Complete spans retain their totals, even when compressed.

Only a mixed span crossing the left edge needs an estimate. Its retained part is split proportionally, rounding down to whole nanoseconds. This can affect both state durations and the denominator if the span contains a pause. `uncertainty()` bounds the absolute error of each duration by at most the configured resolution. Zero guarantees an exact snapshot; a positive bound does not imply an error. When little time was observed, a small absolute error can dominate a ratio.

For `N` states, width `W` and resolution `R`, storage grows on demand with a conservative bound of `64 + 2 × ceil(W / R) + 2` retained checkpoints, each holding `N` durations and a timestamp. Beyond the initial exact history, the sum of two consecutive gaps between retained checkpoints exceeds `R`. Choose a coarser resolution to reduce memory. State changes and snapshots take O(N) time plus amortized eviction. No work runs between calls.

## Origins

`state-window` grew out of [code-paint](https://github.com/geibos/code-paint), a distributed pixel-painting client. We wanted to know how much of the last minute at least one worker spent waiting for work, and why. The [original tracker](https://github.com/geibos/code-paint/blob/c12df7b152fbde129d30b0600717ac2795b40898/crates/app/src/runtime/waits.rs) timed state transitions so the dashboard's refresh rate couldn't skew the result. This crate lets you choose your own states, window width and time resolution.

## Documentation

Read the [API reference](https://docs.rs/state-window) or run `cargo doc --no-deps --open` locally. `cargo test` runs the example and the regression suite. Contributors can run `just verify` with rustfmt, Clippy and [easy-peasy-rust](https://github.com/skatromb/easy-peasy-rust) 1.99.6 on Rust 1.99. The library itself targets Rust 1.85 or newer.

## License

MIT. See `LICENSE` for the full text.
