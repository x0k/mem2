# Development

```sh
nix develop path:.

mk dev      # cargo run on 127.0.0.1:8799
mk test     # unit tests, no network
mk check    # fmt + clippy + tests
mk e2e      # release build + scripts/e2e.sh (real endpoints when .env has a key)
mk bench    # offline 20 000-document benchmark
```

The `mkfile` is just a list of those cargo commands.

If the checkout has no commit yet, pass `path:` to Nix (`nix develop path:.`);
once the files are tracked, plain `nix develop` works too.

The benchmark is offline and needs no API key. See
[`benchmark.md`](benchmark.md) for measured footprint and latency, and
[`architecture.md`](architecture.md) for the module map and request paths.
