#!/usr/bin/env node
// Draft-release safety helpers used by the Release workflow.
//
// The build step creates a draft GitHub Release. Nothing becomes public until
// this script's `publish` command verifies the draft tag/state, the expected
// installers, the installer SHA-256 recorded after signing, the validated
// latest.json manifest, and the updater manifest PR created through the GitHub
// App installation token. Only then does it PATCH draft=false.
//
// This script never prints tokens and never writes to main.

import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import {
  assertNoSecrets,
  parseTag,
  readSignatureFile,
  validateManifest,
} from "./latest-json.mjs";

const API_VERSION = "2022-11-28";
const DEFAULT_API_URL = "https://api.github.com";
const SHA256_RE = /^[a-f0-9]{64}$/;
const MAX_PAGES = 20;
const MANIFEST_PATH = "latest.json";

function parseJson(text, label) {
  try {
    return JSON.parse(text);
  } catch {
    throw new Error(`${label} is not valid JSON`);
  }
}

function validateRepository(repository) {
  const text = String(repository ?? "").trim();
  if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(text) || text.includes("..")) {
    throw new Error(`Invalid GitHub repository: ${JSON.stringify(repository)}`);
  }
  return text;
}

function createClient({ repo, token, fetchImpl, apiUrl = DEFAULT_API_URL }) {
  if (typeof token !== "string" || token.length === 0) {
    throw new Error("GH_TOKEN is not set; a GitHub token is required");
  }

  async function request(
    path,
    { method = "GET", body, raw = false } = {},
  ) {
    const headers = {
      Authorization: `Bearer ${token}`,
      Accept: raw ? "application/octet-stream" : "application/vnd.github+json",
      "X-GitHub-Api-Version": API_VERSION,
      "User-Agent": "VoidLauncher-release-workflow",
      ...(body ? { "Content-Type": "application/json" } : {}),
    };
    const response = await fetchImpl(`${apiUrl}${path}`, {
      method,
      headers,
      body: body ? JSON.stringify(body) : undefined,
    });
    if (response.status === 404) return null;
    if (!response.ok) {
      const text = await response.text();
      throw new Error(
        `GitHub API ${method} ${path} failed with ${response.status}: ${text.slice(0, 500)}`,
      );
    }
    if (raw) {
      return Buffer.from(await response.arrayBuffer());
    }
    const text = await response.text();
    if (!text) return {};
    try {
      return JSON.parse(text);
    } catch {
      return text;
    }
  }

  return { request };
}

async function listReleases(client, repo) {
  const releases = [];
  for (let page = 1; page <= MAX_PAGES; page += 1) {
    const batch = await client.request(
      `/repos/${repo}/releases?per_page=100&page=${page}`,
    );
    if (!Array.isArray(batch)) {
      throw new Error("GitHub returned an unexpected release list");
    }
    releases.push(...batch);
    if (batch.length < 100) return releases;
  }
  throw new Error("Too many releases to verify safely");
}

async function listReleaseAssets(client, repo, releaseId) {
  const assets = [];
  for (let page = 1; page <= MAX_PAGES; page += 1) {
    const batch = await client.request(
      `/repos/${repo}/releases/${releaseId}/assets?per_page=100&page=${page}`,
    );
    if (!Array.isArray(batch)) {
      throw new Error("GitHub returned an unexpected release asset list");
    }
    assets.push(...batch);
    if (batch.length < 100) return assets;
  }
  throw new Error("Too many release assets to verify safely");
}

async function listPullFiles(client, repo, prNumber) {
  const batch = await client.request(
    `/repos/${repo}/pulls/${prNumber}/files?per_page=100`,
  );
  if (!Array.isArray(batch)) {
    throw new Error(`GitHub returned an unexpected file list for PR #${prNumber}`);
  }
  return batch;
}

function readSha256File(path) {
  const value = readFileSync(path, "utf8").trim().toLowerCase();
  if (!SHA256_RE.test(value)) {
    throw new Error(`Invalid SHA-256 value in ${path}`);
  }
  return value;
}

function findUploadedAsset(assets, name) {
  const matches = assets.filter((asset) => asset.name === name);
  if (matches.length === 0) {
    throw new Error(`Expected release asset ${JSON.stringify(name)} is missing`);
  }
  if (matches.length > 1) {
    throw new Error(`Multiple release assets named ${JSON.stringify(name)} were found`);
  }
  const asset = matches[0];
  if (asset.state !== undefined && asset.state !== "uploaded") {
    throw new Error(`Release asset ${JSON.stringify(name)} is not fully uploaded`);
  }
  if (!Number.isFinite(Number(asset.size)) || Number(asset.size) <= 0) {
    throw new Error(`Release asset ${JSON.stringify(name)} is empty`);
  }
  return asset;
}

function expectedDigest(asset) {
  const digest = String(asset.digest ?? "").toLowerCase();
  if (!/^sha256:[a-f0-9]{64}$/.test(digest)) {
    throw new Error(
      `Release asset ${JSON.stringify(asset.name)} has no verifiable SHA-256 digest`,
    );
  }
  return digest.slice("sha256:".length);
}

async function getDraftRelease(client, repo, releaseId, tag) {
  const id = Number(releaseId);
  if (!Number.isInteger(id) || id <= 0) {
    throw new Error("A numeric draft release id is required");
  }
  const release = await client.request(`/repos/${repo}/releases/${id}`);
  if (!release || typeof release !== "object") {
    throw new Error(`Draft release #${id} was not found`);
  }
  if (release.id !== undefined && Number(release.id) !== id) {
    throw new Error(`GitHub returned release #${release.id} instead of #${id}`);
  }
  if (release.draft !== true) {
    throw new Error(`Release #${id} is not a draft; refusing to modify or republish it`);
  }
  if (release.tag_name !== tag) {
    throw new Error(
      `Release #${id} tag ${JSON.stringify(release.tag_name)} does not match ${JSON.stringify(tag)}`,
    );
  }
  if (release.prerelease === true) {
    throw new Error(`Release #${id} is marked as a prerelease; refusing to publish it as stable`);
  }
  const assets = await listReleaseAssets(client, repo, id);
  return { release, assets };
}

export async function assertSafeReleasePreconditions({
  repo,
  tag,
  token,
  fetchImpl = globalThis.fetch,
  apiUrl = DEFAULT_API_URL,
  log = console.log,
}) {
  validateRepository(repo);
  parseTag(tag);
  const client = createClient({ repo, token, fetchImpl, apiUrl });
  const releases = await listReleases(client, repo);
  const matching = releases.filter((release) => release?.tag_name === tag);
  const published = matching.filter((release) => release.draft !== true);
  if (published.length > 0) {
    throw new Error(
      `Published release already exists for ${tag} (#${published[0].id}); refusing to modify it`,
    );
  }
  if (matching.length > 1) {
    throw new Error(`Multiple draft releases exist for ${tag}; refusing to continue`);
  }
  if (matching.length === 1) {
    log(`Found existing draft release #${matching[0].id} for ${tag}; rerun will update it`);
    return { existingDraftId: matching[0].id };
  }
  log(`No existing release for ${tag}; the build step will create a draft release`);
  return { existingDraftId: null };
}

export async function downloadDraftAsset({
  repo,
  tag,
  releaseId,
  assetName,
  outputPath,
  token,
  fetchImpl = globalThis.fetch,
  apiUrl = DEFAULT_API_URL,
  log = console.log,
}) {
  validateRepository(repo);
  parseTag(tag);
  const client = createClient({ repo, token, fetchImpl, apiUrl });
  const { release, assets } = await getDraftRelease(
    client,
    repo,
    releaseId,
    tag,
  );
  const asset = findUploadedAsset(assets, assetName);
  const bytes = await client.request(
    `/repos/${repo}/releases/assets/${asset.id}`,
    { raw: true },
  );
  if (!Buffer.isBuffer(bytes)) {
    throw new Error(`Could not download release asset ${JSON.stringify(assetName)}`);
  }
  if (bytes.length !== Number(asset.size)) {
    throw new Error(
      `Downloaded ${assetName} size ${bytes.length} does not match release asset size ${asset.size}`,
    );
  }
  const sha256 = createHash("sha256").update(bytes).digest("hex");
  const digest = expectedDigest(asset);
  if (sha256 !== digest) {
    throw new Error(`Downloaded ${assetName} does not match its GitHub release digest`);
  }
  writeFileSync(outputPath, bytes);
  log(`Downloaded ${assetName} (${bytes.length} bytes) from draft release #${release.id}`);
  return { assetId: asset.id, size: bytes.length, sha256, path: outputPath };
}

function verifyManifestIdentity(actual, expected, label) {
  const expectedSummary = manifestSummary(expected);
  const actualSummary = actual?.platforms ? manifestSummary(actual) : actual;
  if (
    !actualSummary ||
    actualSummary.version !== expectedSummary.version ||
    actualSummary.url !== expectedSummary.url ||
    actualSummary.signature !== expectedSummary.signature
  ) {
    throw new Error(`${label} does not match the generated updater manifest`);
  }
}

function manifestSummary(manifest) {
  const platform = manifest?.platforms?.["windows-x86_64"];
  return {
    version: manifest?.version,
    url: platform?.url,
    signature: platform?.signature,
  };
}

async function verifyPrResult({
  client,
  repo,
  tag,
  manifest,
  prResultPath,
  log,
}) {
  const prResult = parseJson(
    readFileSync(prResultPath, "utf8"),
    "release PR result",
  );
  verifyManifestIdentity(
    prResult.manifest,
    manifest,
    "Release PR result manifest",
  );
  if (
    !["create-pr", "updated-pr", "unchanged-pr", "skip"].includes(
      prResult.action,
    )
  ) {
    throw new Error("Release PR result has an unexpected action");
  }
  if (prResult.action === "skip") {
    if (prResult.reason !== "main-already-current") {
      throw new Error("Release PR result skipped without proving main is current");
    }
    const file = await client.request(
      `/repos/${repo}/contents/${MANIFEST_PATH}?ref=main`,
    );
    if (!file || file.encoding !== "base64" || typeof file.content !== "string") {
      throw new Error("Could not verify latest.json on main");
    }
    const mainManifest = parseJson(
      Buffer.from(file.content.replace(/\s/g, ""), "base64").toString("utf8"),
      "latest.json on main",
    );
    verifyManifestIdentity(mainManifest, manifest, "latest.json on main");
    log("main already contains the validated updater manifest; no open PR is required");
    return { ...prResult, prNumber: null };
  }

  const parsedTag = parseTag(tag);
  const expectedBranch = `release/latest-json-v${parsedTag.version}`;
  if (prResult.branch !== expectedBranch) {
    throw new Error(
      `Release PR branch ${JSON.stringify(prResult.branch)} does not match ${expectedBranch}`,
    );
  }
  if (!Number.isInteger(prResult.prNumber) || prResult.prNumber <= 0) {
    throw new Error("Release PR result does not reference a valid pull request");
  }
  const pull = await client.request(
    `/repos/${repo}/pulls/${prResult.prNumber}`,
  );
  if (!pull || typeof pull !== "object") {
    throw new Error(`Release PR #${prResult.prNumber} was not found`);
  }
  if (pull.base?.ref !== "main") {
    throw new Error(`Release PR #${prResult.prNumber} does not target main`);
  }
  if (pull.head?.ref !== expectedBranch) {
    throw new Error(
      `Release PR #${prResult.prNumber} head does not match ${expectedBranch}`,
    );
  }
  if (pull.state !== "open" && pull.merged !== true) {
    throw new Error(`Release PR #${prResult.prNumber} is not open or merged`);
  }
  const files = await listPullFiles(client, repo, prResult.prNumber);
  if (
    files.length === 0 ||
    files.length >= 100 ||
    files.some((file) => file.filename !== MANIFEST_PATH) ||
    !files.some((file) => file.filename === MANIFEST_PATH)
  ) {
    throw new Error(
      `Release PR #${prResult.prNumber} must change only ${MANIFEST_PATH}`,
    );
  }
  const branchFile = await client.request(
    `/repos/${repo}/contents/${MANIFEST_PATH}?ref=${encodeURIComponent(expectedBranch)}`,
  );
  if (
    !branchFile ||
    branchFile.encoding !== "base64" ||
    typeof branchFile.content !== "string"
  ) {
    throw new Error(`Could not verify ${MANIFEST_PATH} on ${expectedBranch}`);
  }
  const branchManifest = parseJson(
    Buffer.from(branchFile.content.replace(/\s/g, ""), "base64").toString("utf8"),
    `${MANIFEST_PATH} on ${expectedBranch}`,
  );
  verifyManifestIdentity(branchManifest, manifest, `Release PR branch ${MANIFEST_PATH}`);
  return prResult;
}

export async function publishDraftRelease({
  repo,
  tag,
  releaseId,
  installer,
  expectedAssets = [],
  manifestPath,
  signaturePath,
  sha256Path,
  prResultPath,
  token,
  forbidEnvNames = [],
  fetchImpl = globalThis.fetch,
  apiUrl = DEFAULT_API_URL,
  log = console.log,
}) {
  validateRepository(repo);
  parseTag(tag);
  const manifestText = readFileSync(manifestPath, "utf8");
  const manifest = parseJson(manifestText, "Generated latest.json");
  const signature = readSignatureFile(signaturePath);
  validateManifest(manifest, {
    tag,
    repository: repo,
    installer,
    signature,
  });
  assertNoSecrets(manifestText, { envNames: forbidEnvNames });
  const installerSha256 = readSha256File(sha256Path);
  const expectedNames = [
    ...new Set([installer, ...expectedAssets.filter((name) => name && name !== installer)]),
  ];

  // No GitHub mutation happens before every check below passes.
  const client = createClient({ repo, token, fetchImpl, apiUrl });
  const prResult = await verifyPrResult({
    client,
    repo,
    tag,
    manifest,
    prResultPath,
    log,
  });

  const { release, assets } = await getDraftRelease(
    client,
    repo,
    releaseId,
    tag,
  );
  for (const name of expectedNames) {
    const asset = findUploadedAsset(assets, name);
    if (name === installer) {
      const digest = expectedDigest(asset);
      if (digest !== installerSha256) {
        throw new Error(
          `Draft installer ${installer} digest does not match the signed installer SHA-256`,
        );
      }
    }
  }

  const id = Number(releaseId);
  const updated = await client.request(`/repos/${repo}/releases/${id}`, {
    method: "PATCH",
    body: { draft: false, prerelease: false, make_latest: "true" },
  });
  if (
    !updated ||
    typeof updated !== "object" ||
    updated.draft !== false ||
    updated.tag_name !== tag
  ) {
    throw new Error(`GitHub did not confirm publication of release #${id}`);
  }
  const htmlUrl = updated.html_url ?? release.html_url ?? null;
  log(`Published release #${id} for ${tag}: ${htmlUrl ?? "(no html_url)"}`);
  return {
    action: "published",
    releaseId: id,
    tag,
    htmlUrl,
    prNumber: prResult.prNumber ?? null,
    manifest: manifestSummary(manifest),
    installerSha256,
  };
}

function parseCli(argv) {
  const command = argv[0];
  if (
    command !== "check-preconditions" &&
    command !== "download-asset" &&
    command !== "publish"
  ) {
    throw new Error(
      "Usage: release-draft.mjs <check-preconditions|download-asset|publish> [options]",
    );
  }
  const options = { "expected-asset": [] };
  for (let i = 1; i < argv.length; i += 1) {
    const arg = argv[i];
    if (!arg.startsWith("--")) {
      throw new Error(`Unexpected argument: ${arg}`);
    }
    const key = arg.slice(2);
    const value = argv[i + 1];
    if (value === undefined || value.startsWith("--")) {
      throw new Error(`Missing value for --${key}`);
    }
    i += 1;
    if (key === "expected-asset") options[key].push(value);
    else options[key] = value;
  }
  return { command, options };
}

function requireOption(options, key) {
  const value = options[key];
  if (typeof value !== "string" || value.length === 0) {
    throw new Error(`Missing required option --${key}`);
  }
  return value;
}

async function runCli(argv) {
  const { command, options } = parseCli(argv);
  const repo = requireOption(options, "repo");
  const tag = requireOption(options, "tag");
  const tokenEnv = options["token-env"] ?? "GH_TOKEN";
  const token = process.env[tokenEnv];

  if (command === "check-preconditions") {
    await assertSafeReleasePreconditions({ repo, tag, token });
    return;
  }
  if (command === "download-asset") {
    const releaseId = requireOption(options, "release-id");
    const assetName = requireOption(options, "asset");
    const outputPath = requireOption(options, "output");
    await downloadDraftAsset({
      repo,
      tag,
      releaseId,
      assetName,
      outputPath,
      token,
    });
    return;
  }

  const releaseId = requireOption(options, "release-id");
  const installer = requireOption(options, "installer");
  const manifestPath = requireOption(options, "manifest");
  const signaturePath = requireOption(options, "signature-file");
  const sha256Path = requireOption(options, "sha256-file");
  const prResultPath = requireOption(options, "pr-result");
  const result = await publishDraftRelease({
    repo,
    tag,
    releaseId,
    installer,
    expectedAssets: options["expected-asset"],
    manifestPath,
    signaturePath,
    sha256Path,
    prResultPath,
    token,
    forbidEnvNames: (options["forbid-env"] ?? "")
      .split(",")
      .map((name) => name.trim())
      .filter(Boolean),
  });
  if (options["result-file"]) {
    writeFileSync(options["result-file"], `${JSON.stringify(result, null, 2)}\n`);
  }
}

const isMain =
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href;

if (isMain) {
  runCli(process.argv.slice(2)).catch((error) => {
    console.error(`::error::${error.message}`);
    process.exitCode = 1;
  });
}
