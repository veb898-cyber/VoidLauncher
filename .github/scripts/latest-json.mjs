#!/usr/bin/env node
// Generate and validate the Tauri updater manifest used by the release
// workflow. This script is deliberately dependency-free so it can run in CI
// and in local unit tests without a network or a Tauri installation.

import { createHash, createPublicKey, verify as verifyEd25519 } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const ED25519_SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");

const VERSION_RE =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z.-]+))?(?:\+([0-9A-Za-z.-]+))?$/;
const IDENTIFIER_RE = /^[0-9A-Za-z-]+$/;
const NUMERIC_RE = /^\d+$/;
const PUB_DATE_RE =
  /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?Z$/;
const BASE64_RE = /^[A-Za-z0-9+/]+={0,2}$/;
const REPOSITORY_RE = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;
const INSTALLER_RE = /^[A-Za-z0-9][A-Za-z0-9._+-]*\.(?:exe|msi)$/;

const SECRET_PATTERNS = [
  { name: "PEM private key", re: /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/ },
  { name: "GitHub token", re: /\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})\b/ },
  { name: "AWS access key", re: /\bAKIA[0-9A-Z]{16}\b/ },
  { name: "Slack token", re: /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/ },
  {
    name: "secret environment variable name",
    re: /\b(?:TAURI_SIGNING_PRIVATE_KEY|TAURI_SIGNING_PRIVATE_KEY_PASSWORD|RELEASE_APP_PRIVATE_KEY)\b/,
  },
];

function validateIdentifierList(text, label, { allowLeadingZeros }) {
  const parts = text.split(".");
  if (
    parts.length === 0 ||
    parts.some((part) => part.length === 0 || !IDENTIFIER_RE.test(part))
  ) {
    throw new Error(`${label} contains an empty or invalid identifier`);
  }
  if (!allowLeadingZeros) {
    for (const part of parts) {
      if (NUMERIC_RE.test(part) && part.length > 1 && part.startsWith("0")) {
        throw new Error(
          `${label} numeric identifiers must not have leading zeros`,
        );
      }
    }
  }
  return parts;
}

export function parseVersion(value) {
  const text = String(value ?? "")
    .trim()
    .replace(/^v/, "");
  const match = VERSION_RE.exec(text);
  if (!match) {
    throw new Error(`Invalid semantic version: ${JSON.stringify(value)}`);
  }
  try {
    return {
      version: text,
      // Keep core numbers as strings: SemVer does not impose a size limit and
      // Number would lose precision above Number.MAX_SAFE_INTEGER.
      core: [match[1], match[2], match[3]],
      prerelease:
        match[4] === undefined
          ? []
          : validateIdentifierList(match[4], "Prerelease", {
              allowLeadingZeros: false,
            }),
      build:
        match[5] === undefined
          ? []
          : validateIdentifierList(match[5], "Build metadata", {
              allowLeadingZeros: true,
            }),
    };
  } catch (error) {
    throw new Error(
      `Invalid semantic version ${JSON.stringify(value)}: ${error.message}`,
    );
  }
}

export function parseTag(tag) {
  const text = String(tag ?? "").trim();
  if (!text.startsWith("v")) {
    throw new Error(`Release tag must start with "v": ${JSON.stringify(tag)}`);
  }
  return parseVersion(text);
}

function compareNumericIdentifiers(left, right) {
  // Both values are validated numeric strings without leading zeros. Compare
  // by length first so arbitrarily large identifiers never pass through
  // Number (which would lose precision above MAX_SAFE_INTEGER).
  if (left.length !== right.length) return left.length < right.length ? -1 : 1;
  if (left === right) return 0;
  return left < right ? -1 : 1;
}

function comparePrerelease(left, right) {
  if (left.length === 0 && right.length === 0) return 0;
  // A release has higher precedence than any prerelease of the same core.
  if (left.length === 0) return 1;
  if (right.length === 0) return -1;

  const count = Math.max(left.length, right.length);
  for (let i = 0; i < count; i += 1) {
    if (i >= left.length) return -1;
    if (i >= right.length) return 1;
    const a = left[i];
    const b = right[i];
    const aNumeric = NUMERIC_RE.test(a);
    const bNumeric = NUMERIC_RE.test(b);
    if (aNumeric && bNumeric) {
      const diff = compareNumericIdentifiers(a, b);
      if (diff !== 0) return diff;
    } else if (aNumeric !== bNumeric) {
      return aNumeric ? -1 : 1;
    } else if (a !== b) {
      return a < b ? -1 : 1;
    }
  }
  return 0;
}

export function compareVersions(left, right) {
  const a = parseVersion(left);
  const b = parseVersion(right);
  for (let i = 0; i < 3; i += 1) {
    const diff = compareNumericIdentifiers(a.core[i], b.core[i]);
    if (diff !== 0) return diff;
  }
  // Build metadata is intentionally ignored for precedence (SemVer 2.0.0).
  return comparePrerelease(a.prerelease, b.prerelease);
}

function validateRepository(repository) {
  const text = String(repository ?? "").trim();
  if (!REPOSITORY_RE.test(text) || text.includes("..")) {
    throw new Error(`Invalid GitHub repository: ${JSON.stringify(repository)}`);
  }
  return text;
}

function validateInstaller(installer, version) {
  const text = String(installer ?? "").trim();
  if (
    !INSTALLER_RE.test(text) ||
    text.includes("..") ||
    !text.includes(`_${version}_`)
  ) {
    throw new Error(
      `Installer name must be a safe .exe/.msi asset for version ${version}: ${JSON.stringify(installer)}`,
    );
  }
  return text;
}

export function buildInstallerUrl(repository, tag, installer) {
  const repo = validateRepository(repository);
  const cleanTag = String(tag ?? "").trim();
  const name = String(installer ?? "").trim();
  const url = `https://github.com/${repo}/releases/download/${cleanTag}/${name}`;
  return validateInstallerUrl(url, repo, cleanTag, name);
}

export function validateInstallerUrl(url, repository, tag, installer) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    throw new Error("Installer URL is not a valid URL");
  }
  const expectedPath = `/${repository}/releases/download/${tag}/${installer}`;
  if (
    parsed.protocol !== "https:" ||
    parsed.hostname !== "github.com" ||
    parsed.port !== "" ||
    parsed.username !== "" ||
    parsed.password !== "" ||
    parsed.search !== "" ||
    parsed.hash !== "" ||
    parsed.pathname !== expectedPath
  ) {
    throw new Error(
      `Installer URL must be https://github.com/${repository}/releases/download/${tag}/${installer}`,
    );
  }
  return url;
}

export function normalizeSignature(signature) {
  const text = String(signature ?? "").trim();
  if (text.length < 80) {
    throw new Error("Updater signature is too short");
  }
  if (text.length % 4 === 1 || !/^[A-Za-z0-9+/]+={0,2}$/.test(text)) {
    throw new Error("Updater signature is not valid base64");
  }
  const padded = text + "=".repeat((4 - (text.length % 4)) % 4);
  if (padded.length % 4 !== 0 || !BASE64_RE.test(padded)) {
    throw new Error("Updater signature is not valid base64");
  }
  return text;
}

function validateNotes(notes) {
  if (typeof notes !== "string" || notes.trim().length === 0) {
    throw new Error("Release notes must be a non-empty string");
  }
  if (notes.length > 2000) {
    throw new Error("Release notes are too long");
  }
  if (/[\u0000-\u0008\u000B\u000C\u000E-\u001F]/.test(notes)) {
    throw new Error("Release notes contain control characters");
  }
  return notes;
}

function validatePubDate(pubDate) {
  const text = String(pubDate ?? "").trim();
  if (!PUB_DATE_RE.test(text) || Number.isNaN(Date.parse(text))) {
    throw new Error("pub_date must be an ISO-8601 UTC timestamp");
  }
  return text;
}

export function buildManifest({
  tag,
  repository,
  installer,
  signature,
  notes,
  pubDate,
}) {
  const parsedTag = parseTag(tag);
  const repo = validateRepository(repository);
  const name = validateInstaller(installer, parsedTag.version);
  const sig = normalizeSignature(signature);
  const url = buildInstallerUrl(repo, tag.trim(), name);
  const date = pubDate
    ? validatePubDate(pubDate)
    : new Date().toISOString().replace(/\.\d{3}Z$/, "Z");
  const releaseNotes =
    notes === undefined ? `Release ${tag.trim()}` : validateNotes(notes);

  return {
    version: parsedTag.version,
    notes: releaseNotes,
    pub_date: date,
    platforms: {
      "windows-x86_64": {
        signature: sig,
        url,
      },
    },
  };
}

export function serializeManifest(manifest) {
  return `${JSON.stringify(manifest, null, 2)}\n`;
}

function assertExactKeys(object, expected, label) {
  if (object === null || typeof object !== "object" || Array.isArray(object)) {
    throw new Error(`${label} must be a JSON object`);
  }
  const actual = Object.keys(object).sort();
  const wanted = [...expected].sort();
  if (actual.length !== wanted.length || actual.some((key, i) => key !== wanted[i])) {
    throw new Error(`${label} has unexpected fields`);
  }
}

export function validateManifest(manifest, expected) {
  assertExactKeys(
    manifest,
    ["version", "notes", "pub_date", "platforms"],
    "latest.json",
  );
  const parsedTag = parseTag(expected.tag);
  if (manifest.version !== parsedTag.version) {
    throw new Error(
      `latest.json version ${JSON.stringify(manifest.version)} does not match tag ${expected.tag}`,
    );
  }
  validateNotes(manifest.notes);
  validatePubDate(manifest.pub_date);
  assertExactKeys(
    manifest.platforms,
    ["windows-x86_64"],
    "latest.json platforms",
  );
  const platform = manifest.platforms["windows-x86_64"];
  assertExactKeys(
    platform,
    ["signature", "url"],
    "latest.json windows-x86_64 platform",
  );

  const repository = validateRepository(expected.repository);
  const installer = validateInstaller(
    expected.installer,
    parsedTag.version,
  );
  normalizeSignature(platform.signature);
  if (expected.signature !== undefined) {
    const expectedSignature = normalizeSignature(expected.signature);
    if (platform.signature !== expectedSignature) {
      throw new Error("latest.json signature does not match the signed installer");
    }
  }
  const expectedUrl = buildInstallerUrl(
    repository,
    expected.tag,
    installer,
  );
  if (platform.url !== expectedUrl) {
    throw new Error("latest.json installer URL does not match the release asset");
  }
  return manifest;
}

export function assertNoSecrets(text, { envNames = [], env = process.env } = {}) {
  const value = String(text ?? "");
  for (const { name, re } of SECRET_PATTERNS) {
    if (re.test(value)) {
      throw new Error(`Updater manifest contains something that looks like a ${name}`);
    }
  }
  for (const name of envNames) {
    const secret = env[name];
    if (typeof secret !== "string" || secret.length < 8) continue;
    const normalized = secret.replace(/\r\n/g, "\n");
    if (value.includes(secret) || value.includes(normalized)) {
      // Never include the secret or its value in the error message.
      throw new Error(`Updater manifest contains the value of ${name}`);
    }
  }
  return value;
}

export function readSignatureFile(path) {
  return normalizeSignature(readFileSync(path, "utf8"));
}

function decodeBase64Bytes(value, label) {
  const text = String(value ?? "").trim();
  if (
    text.length === 0 ||
    text.length % 4 === 1 ||
    !/^[A-Za-z0-9+/]+={0,2}$/.test(text)
  ) {
    throw new Error(`${label} is not valid base64`);
  }
  return Buffer.from(text, "base64");
}

function parseUpdaterPublicKey(configuredPubkey) {
  const text = String(configuredPubkey ?? "").trim();
  if (!text) {
    throw new Error("The Tauri updater public key is missing from tauri.conf.json");
  }

  // Tauri stores base64(minisign.pub text) in plugins.updater.pubkey.
  const minisignText = Buffer.from(text, "base64").toString("utf8");
  const lines = minisignText.trim().split(/\r?\n/);
  if (
    lines.length !== 2 ||
    !lines[0].startsWith("untrusted comment: ")
  ) {
    throw new Error("The Tauri updater public key is not a minisign public key file");
  }

  const raw = decodeBase64Bytes(lines[1], "Tauri updater public key");
  if (raw.length !== 42) {
    throw new Error("The Tauri updater public key has an unexpected length");
  }
  const algorithm = raw.subarray(0, 2).toString("hex");
  if (algorithm !== "4564" && algorithm !== "4544") {
    throw new Error("The Tauri updater public key uses an unsupported algorithm");
  }
  return {
    keyId: raw.subarray(2, 10),
    key: raw.subarray(10, 42),
  };
}

function parseUpdaterSignature(signatureText) {
  let text = String(signatureText ?? "").replace(/\r\n/g, "\n").trim();
  // Tauri's .sig file and latest.json signature field contain base64 of the
  // four-line minisign signature text; accept raw minisign text as well.
  if (!text.includes("\n")) {
    text = decodeBase64Bytes(text, "Tauri updater signature")
      .toString("utf8")
      .replace(/\r\n/g, "\n")
      .trim();
  }
  const lines = text.split("\n");
  if (lines.length !== 4) {
    throw new Error("The Tauri updater signature has an unexpected format");
  }
  if (!lines[0].startsWith("untrusted comment: ")) {
    throw new Error("The Tauri updater signature has no untrusted comment");
  }
  if (!lines[2].startsWith("trusted comment: ")) {
    throw new Error("The Tauri updater signature has no trusted comment");
  }

  const primary = decodeBase64Bytes(lines[1], "Tauri updater signature");
  if (primary.length !== 74) {
    throw new Error("The Tauri updater signature has an unexpected length");
  }
  const globalSignature = decodeBase64Bytes(
    lines[3],
    "Tauri updater global signature",
  );
  if (globalSignature.length !== 64) {
    throw new Error("The Tauri updater global signature has an unexpected length");
  }

  const algorithm = primary.subarray(0, 2).toString("hex");
  if (algorithm !== "4564" && algorithm !== "4544") {
    throw new Error("The Tauri updater signature uses an unsupported algorithm");
  }

  return {
    keyId: primary.subarray(2, 10),
    signature: primary.subarray(10, 74),
    trustedComment: lines[2].slice("trusted comment: ".length),
    globalSignature,
    prehashed: algorithm === "4544",
  };
}

/// Verify a Tauri updater minisign signature against the public key embedded in
/// tauri.conf.json. This mirrors tauri-plugin-updater's minisign-verify usage
/// without needing a network call or a private key. It is separate from
/// Windows Authenticode signing; this is only the updater signature.
export function verifyUpdaterSignature({
  installerBytes,
  signatureText,
  pubkey,
}) {
  if (
    !(installerBytes instanceof Uint8Array) ||
    installerBytes.byteLength === 0
  ) {
    throw new Error("Installer bytes are required to verify the updater signature");
  }
  const publicKey = parseUpdaterPublicKey(pubkey);
  const signature = parseUpdaterSignature(signatureText);

  if (!publicKey.keyId.equals(signature.keyId)) {
    throw new Error(
      "The updater signature was created with a different key than tauri.conf.json",
    );
  }

  const message = signature.prehashed
    ? createHash("blake2b512").update(installerBytes).digest()
    : Buffer.from(installerBytes);
  const keyObject = createPublicKey({
    key: Buffer.concat([ED25519_SPKI_PREFIX, publicKey.key]),
    format: "der",
    type: "spki",
  });
  if (!verifyEd25519(null, message, keyObject, signature.signature)) {
    throw new Error("The updater signature does not match the installer");
  }
  const globalMessage = Buffer.concat([
    signature.signature,
    Buffer.from(signature.trustedComment, "utf8"),
  ]);
  if (
    !verifyEd25519(null, globalMessage, keyObject, signature.globalSignature)
  ) {
    throw new Error("The updater signature trusted comment is invalid");
  }
  return true;
}

export function verifyUpdaterSignatureFiles({
  installerPath,
  signaturePath,
  tauriConfigPath,
}) {
  let config;
  try {
    config = JSON.parse(readFileSync(tauriConfigPath, "utf8"));
  } catch (error) {
    throw new Error(`Could not read tauri config for updater verification: ${error.message}`);
  }
  return verifyUpdaterSignature({
    installerBytes: readFileSync(installerPath),
    signatureText: readFileSync(signaturePath, "utf8"),
    pubkey: config?.plugins?.updater?.pubkey,
  });
}

function parseCli(argv) {
  const mode = argv[0];
  if (mode !== "generate" && mode !== "validate") {
    throw new Error("Usage: latest-json.mjs <generate|validate> [options]");
  }
  const options = {};
  for (let i = 1; i < argv.length; i += 1) {
    const arg = argv[i];
    if (!arg.startsWith("--")) {
      throw new Error(`Unexpected argument: ${arg}`);
    }
    const key = arg.slice(2);
    if (key === "dry-run" || key === "quiet") {
      options[key] = true;
      continue;
    }
    const value = argv[i + 1];
    if (value === undefined || value.startsWith("--")) {
      throw new Error(`Missing value for --${key}`);
    }
    options[key] = value;
    i += 1;
  }
  return { mode, options };
}

function requireOption(options, key) {
  const value = options[key];
  if (typeof value !== "string" || value.length === 0) {
    throw new Error(`Missing required option --${key}`);
  }
  return value;
}

function envNames(options) {
  return (options["forbid-env"] ?? "")
    .split(",")
    .map((name) => name.trim())
    .filter(Boolean);
}

function run(argv) {
  const { mode, options } = parseCli(argv);

  if (mode === "generate") {
    const tag = requireOption(options, "tag");
    const repository = requireOption(options, "repository");
    const installer = requireOption(options, "installer");
    const signature = readSignatureFile(
      requireOption(options, "signature-file"),
    );
    const manifest = buildManifest({
      tag,
      repository,
      installer,
      signature,
      notes: options.notes,
      pubDate: options["pub-date"],
    });
    const text = serializeManifest(manifest);
    assertNoSecrets(text, { envNames: envNames(options) });

    if (options["dry-run"]) {
      process.stdout.write(text);
      return;
    }
    const output = requireOption(options, "output");
    writeFileSync(output, text);
    if (!options.quiet) {
      console.log(`Generated ${output} for ${tag} (version ${manifest.version})`);
    }
    return;
  }

  const file = requireOption(options, "file");
  const tag = requireOption(options, "tag");
  const repository = requireOption(options, "repository");
  const installer = requireOption(options, "installer");
  const signature = options["signature-file"]
    ? readSignatureFile(options["signature-file"])
    : undefined;
  let manifest;
  try {
    manifest = JSON.parse(readFileSync(file, "utf8"));
  } catch (error) {
    throw new Error(`latest.json is not valid JSON: ${error.message}`);
  }
  validateManifest(manifest, {
    tag,
    repository,
    installer,
    signature,
  });
  const forbidEnv = envNames(options);
  assertNoSecrets(readFileSync(file, "utf8"), {
    envNames: forbidEnv,
  });
  const installerFile = options["installer-file"];
  const tauriConfig = options["tauri-config"];
  if ((installerFile === undefined) !== (tauriConfig === undefined)) {
    throw new Error(
      "--installer-file and --tauri-config must be provided together",
    );
  }
  if (installerFile !== undefined) {
    if (!signature || !options["signature-file"]) {
      throw new Error(
        "--signature-file is required when verifying the installer signature",
      );
    }
    verifyUpdaterSignatureFiles({
      installerPath: installerFile,
      signaturePath: requireOption(options, "signature-file"),
      tauriConfigPath: tauriConfig,
    });
  }
  if (!options.quiet) {
    console.log(`latest.json is valid for ${tag}`);
  }
}

const isMain =
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href;

if (isMain) {
  try {
    run(process.argv.slice(2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
