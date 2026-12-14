#!/usr/bin/env bash

d:
  mkdir -p data
  cargo run --bin mem2 &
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

g:
  pnpm --filter mem2-collector-gui run check
  pnpm --filter mem2-collector-gui run build
  cargo check -p mem2-collect-gui

gb:
  cargo build -p mem2-collect-gui

gd:
  mkdir -p data
  export MEM2_COLLECT_CONFIG="${MEM2_COLLECT_CONFIG:-$PWD/data/mem2-collect.yaml}"
  if [ ! -e "$MEM2_COLLECT_CONFIG" ]; then printf 'server:\n  url: http://127.0.0.1:8799\n  token_env: MEM2_API_KEY\n' > "$MEM2_COLLECT_CONFIG"; echo "gd: created dev collector config at $MEM2_COLLECT_CONFIG"; fi
  if [ -z "${MEM2_API_KEY:-}" ]; then export MEM2_API_KEY="$(grep -E '^MEM2_TOKEN=' .env | head -1 | cut -d= -f2-)"; fi
  cargo run --bin mem2 &
  backend=$!
  trap 'kill "$backend" 2>/dev/null || true' EXIT INT TERM
  for i in $(seq 1 300); do curl -fs http://127.0.0.1:8799/health >/dev/null 2>&1 && break; kill -0 "$backend" 2>/dev/null || { echo "gd: backend exited before becoming healthy"; exit 1; }; sleep 1; done; curl -fs http://127.0.0.1:8799/health >/dev/null 2>&1 || { echo "gds: backend not healthy after 300s"; exit 1; }
  WEBKIT_DISABLE_DMABUF_RENDERER=1 pnpm --filter mem2-collector-gui exec tauri dev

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
  gradle -p android installDebug && adb shell am start -W -n dev.mem2.android.debug/dev.mem2.android.MainActivity

ar:
  gradle -p android installRelease && adb shell am start -W -n dev.mem2.android/.MainActivity

nb:
  nix build path:.#default

nc:
  nix flake check path:.
