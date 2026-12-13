# Contributing

Issues and pull requests are welcome.

Before opening a pull request, run:

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

To try a change against a running application:

```sh
cargo build
claude mcp add sprig-dev -- $PWD/target/debug/sprig-mcp --url http://localhost:8080/actuator
```

Each tool turns one Actuator response into a short text summary. Keep that logic in a pure function with unit tests, like the existing modules in `src/`.

## Releasing

1. Set the version in `Cargo.toml`, run `cargo build` to update `Cargo.lock`, and rename `Unreleased` in `CHANGELOG.md`.
2. Commit, then tag and push: `git tag v0.5.0 && git push origin main v0.5.0`.

The tag starts two workflows: `Release` builds the binaries, the GitHub release and the Homebrew formula, and `Publish` uploads the crate to crates.io. `Publish` needs a crates.io API token with the `publish-new` and `publish-update` scopes in the repository secret `CARGO_REGISTRY_TOKEN`.
