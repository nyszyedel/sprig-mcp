# Security

Only the latest release gets security fixes.

Please report vulnerabilities privately through [GitHub security advisories](https://github.com/nyszyedel/sprig-mcp/security/advisories/new), not in public issues.

sprig-mcp only reads from the application unless it is started with `--allow-writes`. Credentials passed with `--password` or `--token` are never written to logs or tool output.
