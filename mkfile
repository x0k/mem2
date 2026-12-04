#!/usr/bin/env bash

d:
    cargo run

b:
    cargo build --release

t:
    cargo test --all-targets

f:
    cargo fmt --all

l:
    cargo clippy --all-targets -- -D warnings

c: fmt lint test
    echo "check: fmt, clippy and tests passed"

w:
    cd web && npm run verify

wd:
    cd web && npm run dev

e:
    cargo test --release --test e2e -- --nocapture

ben:
    cargo run --release --bin bench -- --docs 20000

nb:
    nix build path:.#default

nc:
    nix flake check path:.
