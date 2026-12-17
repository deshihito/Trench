# trench-mcp

**Trench MCP** (`trench-mcp`) is a zero-dependency npm binary wrapper for the `trench-mcp` Model Context Protocol (MCP) stdio server — providing coding agents with deterministic 7-dimensional spatial UI layout evaluation (`trench_evaluate`) and zero-regression diffing (`trench_diff`).

## MCP Client Configuration

Add `trench-mcp` via `npx` to your MCP client configuration (Claude Desktop, Cursor, Claude Code, Gemini CLI, Windsurf, etc.):

```json
{
  "mcpServers": {
    "trench": {
      "command": "npx",
      "args": ["-y", "trench-mcp"]
    }
  }
}
```

All wrapper diagnostics are written strictly to `stderr` so the `stdout` JSON-RPC 2.0 stream remains completely clean.

## Supported Platforms

| OS | CPU Architecture | Rust Target Triple |
| :--- | :--- | :--- |
| macOS (`darwin`) | `arm64`, `x64` | `aarch64-apple-darwin`, `x86_64-apple-darwin` |
| Linux (`linux`) | `x64`, `arm64` | `x86_64-unknown-linux-gnu` / `musl`, `aarch64-unknown-linux-gnu` / `musl` |
| Windows (`win32`) | `x64`, `arm64` | `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` |

## Binary Resolution Order

1. `TRENCH_MCP_BIN` environment variable (explicit path override)
2. Prebuilt GitHub Releases binary cached during `first-run on-demand resolution` (`bin/.native/<os>-<arch>/trench-mcp`)
3. Local Cargo workspace build (`$CARGO_TARGET_DIR` / `target/release/trench-mcp` / `~/.cargo/bin/trench-mcp`)
4. System `PATH` native `trench-mcp` binary
5. On-demand download from [GitHub Releases](https://github.com/deshihito/Trench/releases) (skipped if `TRENCH_SKIP_DOWNLOAD=1`)

## Environment Variables

- `TRENCH_MCP_BIN`: Absolute path to a custom `trench-mcp` binary.
- `TRENCH_RELEASE_BASE_URL`: Override the GitHub Releases base URL.
- `TRENCH_SKIP_DOWNLOAD`: Set to `1` to disable network downloads and rely strictly on local Cargo / `PATH` binaries.

## License

MIT
