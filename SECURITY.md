# Security

Only the latest release gets security fixes.

Please report vulnerabilities privately through [GitHub security advisories](https://github.com/nyszyedel/sprig-mcp/security/advisories/new), not in public issues.

sprig-mcp only reads from the application unless it is started with `--allow-writes`. Credentials passed with `--password` or `--token` are never written to logs or tool output.

With `--http`, the MCP endpoint itself has no authentication. It only answers requests for `localhost` and the host names given with `--allowed-host`, which protects against DNS rebinding, but anyone who can reach the port can use the tools. Keep it on localhost or a private network.
