#!/usr/bin/env node
"use strict";

const fs = require("fs");
const http = require("http");
const https = require("https");
const os = require("os");
const path = require("path");
const { spawnSync } = require("child_process");

const pkg = require("../package.json");

const PACKAGE_NAME = "trench-mcp";
const BIN_BASE_NAME = "trench-mcp";
const REPO_SLUG = "deshihito/Trench";
const PACKAGE_ROOT = path.resolve(__dirname, "..");
const MAX_REDIRECTS = 8;
const REQUEST_TIMEOUT_MS = 20000;

const PLATFORM_TARGETS = {
  darwin: {
    x64: {
      triples: ["x86_64-apple-darwin"],
      archiveExts: ["tar.gz"],
      exeExt: "",
    },
    arm64: {
      triples: ["aarch64-apple-darwin"],
      archiveExts: ["tar.gz"],
      exeExt: "",
    },
  },
  linux: {
    x64: {
      triples: ["x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl"],
      archiveExts: ["tar.gz"],
      exeExt: "",
    },
    arm64: {
      triples: ["aarch64-unknown-linux-gnu", "aarch64-unknown-linux-musl"],
      archiveExts: ["tar.gz"],
      exeExt: "",
    },
  },
  win32: {
    x64: {
      triples: ["x86_64-pc-windows-msvc"],
      archiveExts: ["zip", "tar.gz"],
      exeExt: ".exe",
    },
    arm64: {
      triples: ["aarch64-pc-windows-msvc"],
      archiveExts: ["zip", "tar.gz"],
      exeExt: ".exe",
    },
  },
};

function resolvePlatformTarget(platform = process.platform, arch = process.arch) {
  const byPlatform = PLATFORM_TARGETS[platform];
  if (!byPlatform || !byPlatform[arch]) {
    throw new Error(
      `Unsupported platform/architecture: ${platform}-${arch}. Supported combinations: darwin/linux/win32 x x64/arm64.`
    );
  }
  return {
    platform,
    arch,
    key: `${platform}-${arch}`,
    ...byPlatform[arch],
  };
}

function getBinaryFilename(target) {
  return `${BIN_BASE_NAME}${target.exeExt}`;
}

function getVendorBinaryPath(target) {
  return path.join(PACKAGE_ROOT, "bin", ".native", target.key, getBinaryFilename(target));
}

function getCacheBinaryPath(target) {
  const cacheRoot =
    process.env.TRENCH_CACHE_DIR ||
    (process.platform === "win32"
      ? process.env.LOCALAPPDATA || os.tmpdir()
      : process.env.XDG_CACHE_HOME || os.tmpdir());
  return path.join(
    cacheRoot,
    "trench-npm",
    `v${pkg.version}`,
    target.key,
    getBinaryFilename(target)
  );
}

function collectSelfRealPaths() {
  const paths = new Set();
  try {
    paths.add(fs.realpathSync(__filename));
  } catch (_) {
    // Ignore unresolvable self path.
  }
  return paths;
}

function isUsableNativeBinary(filePath, selfRealPaths) {
  try {
    const st = fs.statSync(filePath);
    if (!st.isFile() || st.size === 0) {
      return false;
    }
    if (process.platform !== "win32" && (st.mode & 0o111) === 0) {
      return false;
    }
    const real = fs.realpathSync(filePath);
    if (selfRealPaths && selfRealPaths.has(real)) {
      return false;
    }
    if (process.platform !== "win32") {
      const fd = fs.openSync(real, "r");
      try {
        const header = Buffer.alloc(2);
        const readBytes = fs.readSync(fd, header, 0, 2, 0);
        if (readBytes >= 2 && header[0] === 0x23 && header[1] === 0x21) {
          return false;
        }
      } finally {
        fs.closeSync(fd);
      }
    }
    return true;
  } catch (_) {
    return false;
  }
}

function findLocalCargoBinary(target, selfRealPaths) {
  const binFile = getBinaryFilename(target);
  const candidates = [];

  if (process.env.CARGO_TARGET_DIR) {
    candidates.push(path.join(process.env.CARGO_TARGET_DIR, "release", binFile));
    candidates.push(path.join(process.env.CARGO_TARGET_DIR, "debug", binFile));
  }

  for (const startDir of [PACKAGE_ROOT, process.cwd()]) {
    let dir = path.resolve(startDir);
    for (let depth = 0; depth < 8; depth += 1) {
      if (fs.existsSync(path.join(dir, "Cargo.toml"))) {
        candidates.push(path.join(dir, "target", "release", binFile));
        candidates.push(path.join(dir, "target", "debug", binFile));
      }
      const parent = path.dirname(dir);
      if (parent === dir) {
        break;
      }
      dir = parent;
    }
  }

  const cargoHome =
    process.env.CARGO_HOME || path.join(os.homedir(), ".cargo");
  candidates.push(path.join(cargoHome, "bin", binFile));

  for (const candidate of candidates) {
    if (isUsableNativeBinary(candidate, selfRealPaths)) {
      return candidate;
    }
  }
  return null;
}

function findInSystemPath(target, selfRealPaths) {
  const rawPath = process.env.PATH || "";
  if (!rawPath) {
    return null;
  }
  const binFile = getBinaryFilename(target);
  for (const entry of rawPath.split(path.delimiter)) {
    if (!entry) {
      continue;
    }
    const normalized = path.normalize(entry);
    if (
      normalized.endsWith(path.join("node_modules", ".bin")) ||
      normalized.includes(`${path.sep}_npx${path.sep}`)
    ) {
      continue;
    }
    const candidate = path.join(normalized, binFile);
    if (isUsableNativeBinary(candidate, selfRealPaths)) {
      return candidate;
    }
  }
  return null;
}

function resolveExistingBinary(target) {
  const selfRealPaths = collectSelfRealPaths();

  if (process.env.TRENCH_MCP_BIN) {
    const custom = path.resolve(process.env.TRENCH_MCP_BIN);
    if (fs.existsSync(custom) && fs.statSync(custom).isFile()) {
      return custom;
    }
    throw new Error(`TRENCH_MCP_BIN points to a missing file: ${custom}`);
  }

  for (const prebuilt of [
    getVendorBinaryPath(target),
    getCacheBinaryPath(target),
  ]) {
    if (isUsableNativeBinary(prebuilt, selfRealPaths)) {
      return prebuilt;
    }
  }

  const cargoBin = findLocalCargoBinary(target, selfRealPaths);
  if (cargoBin) {
    return cargoBin;
  }

  const pathBin = findInSystemPath(target, selfRealPaths);
  if (pathBin) {
    return pathBin;
  }

  return null;
}

function buildCandidateAssetNames(target, version) {
  const names = [];
  for (const triple of target.triples) {
    for (const ext of target.archiveExts) {
      names.push(`${BIN_BASE_NAME}-v${version}-${triple}.${ext}`);
      names.push(`${BIN_BASE_NAME}-${triple}.${ext}`);
      // Also support unified workspace archives bundling both `trench` and `trench-mcp`.
      names.push(`trench-v${version}-${triple}.${ext}`);
      names.push(`trench-${triple}.${ext}`);
    }
    names.push(`${BIN_BASE_NAME}-v${version}-${triple}${target.exeExt}`);
    names.push(`${BIN_BASE_NAME}-${triple}${target.exeExt}`);
  }
  for (const ext of target.archiveExts) {
    names.push(`${BIN_BASE_NAME}-${target.platform}-${target.arch}.${ext}`);
    names.push(`trench-${target.platform}-${target.arch}.${ext}`);
  }
  names.push(`${BIN_BASE_NAME}-${target.platform}-${target.arch}${target.exeExt}`);
  return names;
}

function downloadBuffer(url, redirectsLeft = MAX_REDIRECTS) {
  return new Promise((resolve, reject) => {
    const client = url.startsWith("https:") ? https : http;
    const req = client.get(
      url,
      {
        headers: {
          "User-Agent": `${PACKAGE_NAME}/${pkg.version} (+https://github.com/${REPO_SLUG})`,
          Accept: "application/octet-stream",
        },
        timeout: REQUEST_TIMEOUT_MS,
      },
      (res) => {
        const status = res.statusCode || 0;
        if (
          status >= 300 &&
          status < 400 &&
          res.headers.location &&
          redirectsLeft > 0
        ) {
          res.resume();
          const nextUrl = new URL(res.headers.location, url).toString();
          resolve(downloadBuffer(nextUrl, redirectsLeft - 1));
          return;
        }
        if (status !== 200) {
          res.resume();
          const err = new Error(`HTTP ${status} for ${url}`);
          err.statusCode = status;
          reject(err);
          return;
        }
        const chunks = [];
        res.on("data", (chunk) => chunks.push(chunk));
        res.on("end", () => resolve(Buffer.concat(chunks)));
      }
    );

    req.on("timeout", () => {
      req.destroy(new Error(`Request timed out after ${REQUEST_TIMEOUT_MS}ms: ${url}`));
    });
    req.on("error", reject);
  });
}

function findFileRecursive(rootDir, targetFilename) {
  const entries = fs.readdirSync(rootDir, { withFileTypes: true });
  for (const entry of entries) {
    const full = path.join(rootDir, entry.name);
    if (entry.isFile() && entry.name === targetFilename) {
      return full;
    }
    if (entry.isDirectory()) {
      const nested = findFileRecursive(full, targetFilename);
      if (nested) {
        return nested;
      }
    }
  }
  return null;
}

function extractArchiveToBinary(archivePath, assetName, extractDir, binFilename) {
  if (assetName.endsWith(".tar.gz") || assetName.endsWith(".tgz")) {
    const res = spawnSync("tar", ["-xzf", archivePath, "-C", extractDir], {
      stdio: "pipe",
      windowsHide: true,
    });
    if (res.status !== 0) {
      throw new Error(
        `Failed to extract tar.gz archive: ${(res.stderr || "").toString().trim()}`
      );
    }
  } else if (assetName.endsWith(".zip")) {
    if (process.platform === "win32") {
      const tarRes = spawnSync("tar", ["-xf", archivePath, "-C", extractDir], {
        stdio: "pipe",
        windowsHide: true,
      });
      if (tarRes.status !== 0) {
        const psCmd = `Expand-Archive -LiteralPath '${archivePath.replace(/'/g, "''")}' -DestinationPath '${extractDir.replace(/'/g, "''")}' -Force`;
        const psRes = spawnSync(
          "powershell.exe",
          ["-NoProfile", "-NonInteractive", "-Command", psCmd],
          { stdio: "pipe", windowsHide: true }
        );
        if (psRes.status !== 0) {
          throw new Error(
            `Failed to extract zip archive: ${(psRes.stderr || "").toString().trim()}`
          );
        }
      }
    } else {
      const unzipRes = spawnSync("unzip", ["-q", archivePath, "-d", extractDir], {
        stdio: "pipe",
      });
      if (unzipRes.status !== 0) {
        throw new Error(
          `Failed to extract zip archive: ${(unzipRes.stderr || "").toString().trim()}`
        );
      }
    }
  } else {
    const directDest = path.join(extractDir, binFilename);
    fs.copyFileSync(archivePath, directDest);
  }

  const found = findFileRecursive(extractDir, binFilename);
  if (!found) {
    throw new Error(`Archive '${assetName}' did not contain '${binFilename}'.`);
  }
  return found;
}

function selectWritableDestination(target) {
  for (const dest of [getVendorBinaryPath(target), getCacheBinaryPath(target)]) {
    try {
      fs.mkdirSync(path.dirname(dest), { recursive: true });
      fs.accessSync(path.dirname(dest), fs.constants.W_OK);
      return dest;
    } catch (_) {
      // Try next writable destination.
    }
  }
  throw new Error("Unable to locate a writable directory for Trench MCP binary cache.");
}

async function downloadReleaseBinary(target) {
  const version = process.env.TRENCH_VERSION || pkg.version;
  const baseUrl = (
    process.env.TRENCH_RELEASE_BASE_URL ||
    `https://github.com/${REPO_SLUG}/releases/download/v${version}`
  ).replace(/\/+$/, "");

  const candidates = buildCandidateAssetNames(target, version);
  const binFilename = getBinaryFilename(target);
  let lastError = null;

  for (const assetName of candidates) {
    const url = `${baseUrl}/${assetName}`;
    let payload;
    try {
      payload = await downloadBuffer(url);
    } catch (err) {
      lastError = err;
      if (err && err.statusCode === 404) {
        continue;
      }
      break;
    }

    const workDir = fs.mkdtempSync(path.join(os.tmpdir(), "trench-mcp-dl-"));
    try {
      const archivePath = path.join(workDir, assetName);
      const extractDir = path.join(workDir, "extracted");
      fs.mkdirSync(extractDir, { recursive: true });
      fs.writeFileSync(archivePath, payload);

      let extractedBin;
      try {
        extractedBin = extractArchiveToBinary(
          archivePath,
          assetName,
          extractDir,
          binFilename
        );
      } catch (extractErr) {
        lastError = extractErr;
        continue;
      }

      const finalDest = selectWritableDestination(target);
      const stagedDest = `${finalDest}.tmp-${process.pid}`;
      fs.copyFileSync(extractedBin, stagedDest);
      if (process.platform !== "win32") {
        fs.chmodSync(stagedDest, 0o755);
      }
      fs.renameSync(stagedDest, finalDest);
      return finalDest;
    } finally {
      try {
        fs.rmSync(workDir, { recursive: true, force: true });
      } catch (_) {
        // Ignore cleanup failure.
      }
    }
  }

  throw (
    lastError ||
    new Error(
      `No prebuilt binary found at ${baseUrl} for ${target.key} (v${version}).`
    )
  );
}

function execNativeSync(binaryPath, args) {
  const result = spawnSync(binaryPath, args, {
    stdio: "inherit",
    env: process.env,
    windowsHide: true,
  });

  if (result.error) {
    process.stderr.write(
      `[${PACKAGE_NAME}] Failed to spawn '${binaryPath}': ${result.error.message}\n`
    );
    process.exit(2);
  }

  if (typeof result.status === "number") {
    process.exit(result.status);
  }

  if (result.signal) {
    const signals = (os.constants && os.constants.signals) || {};
    const sigNum = signals[result.signal];
    process.exit(typeof sigNum === "number" ? 128 + sigNum : 1);
  }

  process.exit(1);
}

async function runPostinstall() {
  if (process.env.TRENCH_SKIP_DOWNLOAD === "1") {
    return;
  }
  try {
    const target = resolvePlatformTarget();
    if (resolveExistingBinary(target)) {
      return;
    }
    await downloadReleaseBinary(target);
  } catch (err) {
    process.stderr.write(
      `[${PACKAGE_NAME}] prebuilt binary fetch skipped (${err.message}). Will fall back to local PATH / Cargo build or retry on run.\n`
    );
  }
}

async function main() {
  const args = process.argv.slice(2);
  if (args.length === 1 && args[0] === "--trench-postinstall") {
    await runPostinstall();
    return;
  }

  let target;
  try {
    target = resolvePlatformTarget();
  } catch (err) {
    process.stderr.write(`[${PACKAGE_NAME}] ${err.message}\n`);
    process.exit(2);
  }

  let existing = null;
  try {
    existing = resolveExistingBinary(target);
  } catch (err) {
    process.stderr.write(`[${PACKAGE_NAME}] ${err.message}\n`);
    process.exit(2);
  }

  if (existing) {
    execNativeSync(existing, args);
    return;
  }

  if (process.env.TRENCH_SKIP_DOWNLOAD === "1") {
    process.stderr.write(
      `[${PACKAGE_NAME}] 'trench-mcp' binary not found locally and TRENCH_SKIP_DOWNLOAD=1 is set.\n`
    );
    process.exit(2);
  }

  try {
    // Log strictly to stderr so stdout JSON-RPC 2.0 stream remains clean for MCP clients.
    process.stderr.write(
      `[${PACKAGE_NAME}] Downloading prebuilt '${BIN_BASE_NAME}' binary for ${target.key} (v${pkg.version})...\n`
    );
    const downloaded = await downloadReleaseBinary(target);
    execNativeSync(downloaded, args);
  } catch (err) {
    process.stderr.write(
      `[${PACKAGE_NAME}] Unable to locate or download the 'trench-mcp' binary (${err.message}).\n` +
        `Install via Cargo ('cargo install trench-mcp' or build the workspace) or set TRENCH_MCP_BIN=/path/to/trench-mcp.\n`
    );
    process.exit(2);
  }
}

if (require.main === module) {
  main();
}

module.exports = {
  BIN_BASE_NAME,
  PACKAGE_NAME,
  resolveExistingBinary,
  resolvePlatformTarget,
};
