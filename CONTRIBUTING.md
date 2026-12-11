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
