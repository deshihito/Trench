# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `0.1.x` | Yes |

## Supply-Chain & Execution Guarantees

- **Zero External Crate Dependencies**: `trench-core`, `trench-cli`, and `trench-mcp` are built solely on the Rust 2021 standard library (`std`), eliminating third-party Cargo dependency supply-chain risks.
- **Zero Install Hooks**: Neither the Cargo crates nor the `npm` launcher wrappers (`trench-ui`, `trench-mcp`) define `build.rs` network hooks or `npm` `preinstall` / `install` / `postinstall` lifecycle hooks.
- **Release Integrity**: Every official GitHub Release publishes per-archive `.sha256` files and a consolidated `SHA256SUMS.txt`.
- **Local Loopback CDP Boundary**: `trench` communicates exclusively with a local Headless Chrome / Chromium instance over `127.0.0.1` via Chrome DevTools Protocol (`DOMSnapshot.captureSnapshot`) and cleans up temporary browser profiles via RAII `Drop` guards.

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub issues.

Instead, please report vulnerabilities privately via **[GitHub Private Vulnerability Reporting](https://github.com/deshihito/Trench/security/advisories/new)**. We aim to acknowledge reports within 72 hours and coordinate a fix and advisory before public disclosure.
