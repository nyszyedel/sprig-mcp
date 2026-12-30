#!/usr/bin/env bash
# The step of action.yml: installs sprig-mcp for this job and diagnoses the application.
set -euo pipefail

releases=https://github.com/nyszyedel/sprig-mcp/releases
if [ "$VERSION" = latest ]; then
  release=$releases/latest/download
else
  release=$releases/download/v${VERSION#v}
fi

export SPRIG_MCP_UNMANAGED_INSTALL=$RUNNER_TEMP/sprig-mcp
curl --proto '=https' --tlsv1.2 -LsSf "$release/sprig-mcp-installer.sh" | sh >/dev/null

# An input that is not set arrives as an empty variable, which is not the same as none.
for name in SPRIG_IGNORE SPRIG_TOKEN SPRIG_USERNAME SPRIG_PASSWORD; do
  [ -n "${!name}" ] || unset "$name"
done

arguments=(--diagnose --url "$URL")
if [ "$WAIT" != 0 ]; then
  arguments+=(--wait "$WAIT")
fi

# Versions before 0.9.0 do not know the option.
if "$SPRIG_MCP_UNMANAGED_INSTALL/sprig-mcp" --help | grep -q -- --format; then
  arguments+=(--format github)
fi

failed=0
report=$("$SPRIG_MCP_UNMANAGED_INSTALL/sprig-mcp" "${arguments[@]}" 2>&1) || failed=1
echo "$report"
{
  echo '### Spring Boot diagnosis'
  echo '```'
  echo "$report" | sed '/^::error /d'
  echo '```'
} >>"$GITHUB_STEP_SUMMARY"
exit "$failed"
