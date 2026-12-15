# Security

Only the latest release gets security fixes.

Please report vulnerabilities privately through [GitHub security advisories](https://github.com/nyszyedel/sprig-mcp/security/advisories/new), not in public issues.

sprig-mcp only reads from the application unless it is started with `--allow-writes`. Credentials passed with `--password` or `--token` are never written to logs or tool output.

With `--http`, the MCP endpoint has no authentication unless a token is set with `--http-token`. It only answers requests for `localhost` and the host names given with `--allowed-host`, which protects against DNS rebinding, but without a token anyone who can reach the port can use the tools. Connections are not encrypted, so keep the port on localhost or a private network, or put a TLS proxy in front of it.
