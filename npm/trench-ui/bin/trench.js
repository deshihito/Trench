#!/usr/bin/env node
"use strict";

const os = require("os");
const { spawnSync } = require("child_process");
const {
  PACKAGE_NAME,
  ensureBinary,
  resolveExistingBinary,
  resolvePlatformTarget,
} = require("../install");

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

async function main() {
  const args = process.argv.slice(2);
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

  try {
    const downloaded = await ensureBinary();
    execNativeSync(downloaded, args);
  } catch (err) {
    process.stderr.write(
      `[${PACKAGE_NAME}] Unable to locate or download the 'trench' binary (${err.message}).\n` +
        `Install via Cargo ('cargo install trench-cli' or build the workspace) or set TRENCH_BIN=/path/to/trench.\n`
    );
    process.exit(2);
  }
}

main();
