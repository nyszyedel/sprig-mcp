# Contributing

Issues and pull requests are welcome.

Before opening a pull request, run:

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

Each tool turns one Actuator response into a short text summary. Keep that logic in a pure function with unit tests, like the existing modules in `src/`.
