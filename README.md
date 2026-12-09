# sprig-mcp

MCP server that lets AI agents inspect a running Spring Boot application through its Actuator endpoints.

A single binary, no JVM or Node.js needed.

## Tools

| Tool | Actuator endpoint | What it answers |
|---|---|---|
| `health` | `/health` | Is the application up, which component is down? |
| `mappings` | `/mappings` | Which HTTP endpoints exist and which controller method handles them? |

## Usage

Build it:

```bash
cargo install --path .
```

Add it to Claude Code:

```bash
claude mcp add sprig -- sprig-mcp --url http://localhost:8080/actuator
```

The application needs the endpoints exposed, for example in `application.properties`:

```properties
management.endpoints.web.exposure.include=health,mappings
```

## License

Apache-2.0
