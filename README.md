# sprig-mcp

MCP server that lets AI agents inspect a running Spring Boot application through its Actuator endpoints.

A single binary, no JVM or Node.js needed.

## Tools

| Tool | Actuator endpoint | What it answers |
|---|---|---|
| `health` | `/health` | Is the application up, which component is down? |
| `mappings` | `/mappings` | Which HTTP endpoints exist and which controller method handles them? |
| `beans` | `/beans` | Which beans match a name or class, what do they depend on and who uses them? |
| `config` | `/env` | Which value does a property have, where does it come from and what does it override? |
| `conditions` | `/conditions` | Why is an auto-configuration or bean method active or not? |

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
management.endpoints.web.exposure.include=health,mappings,beans,env,conditions
```

Property values are masked by default. To let the agent see them:

```properties
management.endpoint.env.show-values=always
```

## License

Apache-2.0
