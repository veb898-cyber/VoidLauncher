#!/usr/bin/env node
// Validate that the release credentials are present and look plausible before
// asking the expensive release steps to run. This script never prints the
// values (or their lengths): only generic diagnostics.

import { pathToFileURL } from "node:url";

export function checkReleaseAppSecrets(env = process.env) {
  const appId = String(env.RELEASE_APP_ID ?? "").trim();
  const privateKey = String(env.RELEASE_APP_PRIVATE_KEY ?? "").trim();

  if (!appId || !privateKey) {
    throw new Error(
      "RELEASE_APP_ID and RELEASE_APP_PRIVATE_KEY must both be configured",
    );
  }
  if (!/^\d+$/.test(appId)) {
    throw new Error("RELEASE_APP_ID must be the numeric GitHub App ID");
  }
  if (
    !privateKey.includes("BEGIN") ||
    !privateKey.includes("PRIVATE KEY") ||
    !privateKey.includes("END")
  ) {
    throw new Error(
      "RELEASE_APP_PRIVATE_KEY must be a PEM private key (BEGIN/END PRIVATE KEY)",
    );
  }
  return { appId };
}

export function checkReleaseSigningSecrets(env = process.env) {
  const privateKey = String(env.TAURI_SIGNING_PRIVATE_KEY ?? "").trim();
  const password = String(env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? "");

  if (!privateKey) {
    throw new Error("TAURI_SIGNING_PRIVATE_KEY must be configured");
  }
  if (password.length === 0) {
    throw new Error("TAURI_SIGNING_PRIVATE_KEY_PASSWORD must be configured");
  }

  const normalized = privateKey.replace(/\r\n/g, "\n");
  if (normalized.startsWith("untrusted comment:")) {
    return { format: "raw-minisign" };
  }

  // The Tauri CLI expects a base64 string whose decoded content is the
  // minisign text key file. Accept that form without printing any key bytes.
  let decoded = "";
  try {
    decoded = Buffer.from(privateKey, "base64").toString("utf8");
  } catch {
    decoded = "";
  }
  if (decoded.replace(/\r\n/g, "\n").startsWith("untrusted comment:")) {
    return { format: "base64-minisign" };
  }

  throw new Error(
    "TAURI_SIGNING_PRIVATE_KEY must be base64-encoded or raw minisign secret key text",
  );
}

const isMain =
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href;

if (isMain) {
  try {
    checkReleaseAppSecrets();
    checkReleaseSigningSecrets();
    console.log("Release secrets are present.");
  } catch (error) {
    console.error(`::error::${error.message}`);
    process.exitCode = 1;
  }
}
