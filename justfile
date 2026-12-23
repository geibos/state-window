default:
    @just --list

check:
    cargo easy-peasy --diff
    cargo fmt --all --check
    cargo clippy --locked --all-targets -- -D warnings

test:
    cargo test --locked

doc:
    RUSTDOCFLAGS='-D warnings' cargo doc --locked --no-deps

verify: check test doc
