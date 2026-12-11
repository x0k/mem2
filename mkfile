#!/usr/bin/env bash

d:
    mkdir -p data
    cargo run &
    backend=$!
    trap 'kill "$backend" 2>/dev/null || true' EXIT INT TERM
    pnpm --filter mem2-web run dev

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

ui:
    pnpm --filter mem2-ui run verify

w:
    pnpm --filter mem2-web run verify

wd:
    pnpm --filter mem2-web run dev

ext:
    pnpm --filter mem2-extension run verify

extd:
    pnpm --filter mem2-extension run dev

docs:
    pnpm --filter mem2-docs run verify

docsd:
    pnpm --filter mem2-docs run dev

e:
    cargo test --release --test e2e -- --nocapture

ben:
    cargo run --release --bin bench -- --docs 20000

ab:
    gradle -p android assembleDebug

ad:
    gradle -p android installDebug && adb shell am start -W -n dev.mem2.android/.MainActivity

ar:
    gradle -p android installRelease && adb shell am start -W -n dev.mem2.android/.MainActivity

nb:
    nix build path:.#default

nc:
    nix flake check path:.
