# trench-ui

**Trench** (`trench-ui`) is a zero-dependency npm binary wrapper for the `trench` CLI — a deterministic spatial UI/UX layout evaluation engine and CI quality gate designed to eliminate AI-generated visual layout slop.

## Quick Start

Run directly without installation via `npx`:

```bash
# Evaluate a live dev server or local HTML file across desktop/tablet/mobile viewports
npx trench-ui check http://localhost:3000
npx trench-ui check ./dist/index.html --min-score 0.85 --out before.json

# Verify layout improvements and guard against regressions
npx trench-ui diff before.json http://localhost:3000
```

Or install globally / in project `devDependencies`:

```bash
npm install -D trench-ui
npx trench check http://localhost:3000 --json
```

## Supported Platforms

| OS | CPU Architecture | Rust Target Triple |
| :--- | :--- | :--- |
| macOS (`darwin`) | `arm64`, `x64` | `aarch64-apple-darwin`, `x86_64-apple-darwin` |
| Linux (`linux`) | `x64`, `arm64` | `x86_64-unknown-linux-gnu` / `musl`, `aarch64-unknown-linux-gnu` / `musl` |
| Windows (`win32`) | `x64`, `arm64` | `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` |

## Binary Resolution Order

1. `TRENCH_BIN` environment variable (explicit path override)
2. Prebuilt GitHub Releases binary cached during `first-run on-demand resolution` (`bin/.native/<os>-<arch>/trench`)
3. Local Cargo workspace build (`$CARGO_TARGET_DIR` / `target/release/trench` / `~/.cargo/bin/trench`)
4. System `PATH` native `trench` binary
5. On-demand download from [GitHub Releases](https://github.com/deshihito/Trench/releases) (skipped if `TRENCH_SKIP_DOWNLOAD=1`)

## Environment Variables

- `TRENCH_BIN`: Absolute path to a custom `trench` binary.
- `TRENCH_RELEASE_BASE_URL`: Override the GitHub Releases base URL (for mirrors or offline registries).
- `TRENCH_SKIP_DOWNLOAD`: Set to `1` to disable network downloads and rely strictly on local Cargo / `PATH` binaries.

## License

MIT
