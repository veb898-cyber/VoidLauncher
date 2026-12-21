import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { buildManifest, serializeManifest } from "./latest-json.mjs";
import {
  assertSafeReleasePreconditions,
  downloadDraftAsset,
  publishDraftRelease,
} from "./release-draft.mjs";

const REPO = "veb898-cyber/VoidLauncher";
const TAG = "v1.6.0";
const VERSION = "1.6.0";
const INSTALLER = "VoidLauncher_1.6.0_x64-setup.exe";
const MSI = "VoidLauncher_1.6.0_x64_en-US.msi";
const TOKEN = "test-github-token-value";
const INSTALLER_BYTES = Buffer.from("signed installer bytes\n".repeat(80));
const MSI_BYTES = Buffer.from("msi bytes\n".repeat(80));
const INSTALLER_SHA256 = createHash("sha256").update(INSTALLER_BYTES).digest("hex");
const MSI_SHA256 = createHash("sha256").update(MSI_BYTES).digest("hex");
const SIGNATURE = Buffer.from(
  "voidlauncher updater signature ".repeat(8),
).toString("base64");
const MANIFEST = buildManifest({
  tag: TAG,
  repository: REPO,
  installer: INSTALLER,
  signature: SIGNATURE,
  notes: `Release ${TAG}`,
  pubDate: "2026-12-21T00:00:00Z",
});
const MANIFEST_TEXT = serializeManifest(MANIFEST);

function response(status, body) {
  if (body instanceof Uint8Array) {
    return new Response(body, { status });
  }
  return new Response(typeof body === "string" ? body : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

class FakeGitHub {
  constructor({
    releases = [],
    draft = null,
    assets = [],
    pull = null,
    pullFiles = [{ filename: "latest.json" }],
    mainManifest = MANIFEST_TEXT,
    patchError = null,
  } = {}) {
    this.releases = releases;
    this.draft = draft;
    this.assets = assets;
    this.pull = pull;
    this.pullFiles = pullFiles;
    this.mainManifest = mainManifest;
    this.patchError = patchError;
    this.mutations = [];
    this.requests = [];
    this.branchManifest = MANIFEST_TEXT;
  }

  release() {
    return {
      id: 777,
      tag_name: TAG,
      draft: true,
      prerelease: false,
      html_url: "https://github.com/veb898-cyber/VoidLauncher/releases/tag/v1.6.0",
      ...this.draft,
    };
  }

  pullObject() {
    return {
      number: 42,
      state: "open",
      merged: false,
      base: { ref: "main" },
      head: { ref: "release/latest-json-v1.6.0" },
      html_url: "https://github.com/veb898-cyber/VoidLauncher/pull/42",
      ...this.pull,
    };
  }

  async fetch(url, init = {}) {
    const parsed = new URL(url);
    const method = (init.method ?? "GET").toUpperCase();
    const path = parsed.pathname;
    const body = init.body ? JSON.parse(init.body) : undefined;
    this.requests.push({ method, url, body, headers: init.headers });
    const prefix = `/repos/${REPO}`;
    if (!path.startsWith(prefix)) return response(404, { message: "not found" });
    const rest = path.slice(prefix.length);
    const recordMutation = () => {
      if (method !== "GET") this.mutations.push({ method, path, body });
    };

    if (method === "GET" && rest === "/releases") {
      return response(200, this.releases);
    }
    if (method === "GET" && rest === "/releases/777") {
      return response(200, this.release());
    }
    if (method === "GET" && rest === "/releases/777/assets") {
      return response(200, this.assets);
    }
    if (method === "GET" && rest.startsWith("/releases/assets/")) {
      const id = Number(rest.split("/").pop());
      const asset = this.assets.find((item) => item.id === id);
      if (!asset) return response(404, { message: "not found" });
      if (asset.name === INSTALLER) return response(200, INSTALLER_BYTES);
      if (asset.name === MSI) return response(200, MSI_BYTES);
      return response(404, { message: "not found" });
    }
    if (method === "PATCH" && rest === "/releases/777") {
      if (this.patchError) return response(500, { message: this.patchError });
      recordMutation();
      if (this.draft) this.draft = { ...this.draft, ...body };
      else this.draft = { ...body };
      return response(200, this.release());
    }
    if (method === "GET" && rest === "/contents/latest.json") {
      const ref = parsed.searchParams.get("ref");
      if (ref === "main") {
        return response(200, {
          encoding: "base64",
          content: Buffer.from(this.mainManifest, "utf8").toString("base64"),
        });
      }
      if (ref === "release/latest-json-v1.6.0") {
        return response(200, {
          encoding: "base64",
          content: Buffer.from(this.branchManifest, "utf8").toString("base64"),
        });
      }
      return response(404, { message: "not found" });
    }
    if (method === "GET" && rest === "/pulls/42") {
      if (!this.pull && !this.pullFiles) return response(404, { message: "not found" });
      if (this.pull === false) return response(404, { message: "not found" });
      return response(200, this.pullObject());
    }
    if (method === "GET" && rest === "/pulls/42/files") {
      return response(200, this.pullFiles);
    }
    return response(404, { message: `unhandled ${method} ${rest}` });
  }
}

function standardAssets() {
  return [
    {
      id: 1,
      name: INSTALLER,
      size: INSTALLER_BYTES.length,
      state: "uploaded",
      digest: `sha256:${INSTALLER_SHA256}`,
    },
    {
      id: 2,
      name: MSI,
      size: MSI_BYTES.length,
      state: "uploaded",
      digest: `sha256:${MSI_SHA256}`,
    },
  ];
}

function makeWorkspace(overrides = {}) {
  const dir = mkdtempSync(join(tmpdir(), "vl-release-draft-"));
  const files = {
    manifest: join(dir, "latest.json"),
    signature: join(dir, "installer.exe.sig"),
    sha256: join(dir, "installer.sha256"),
    prResult: join(dir, "release-pr-result.json"),
  };
  writeFileSync(files.manifest, overrides.manifestText ?? MANIFEST_TEXT);
  writeFileSync(files.signature, overrides.signature ?? `${SIGNATURE}\n`);
  writeFileSync(files.sha256, overrides.sha256 ?? `${INSTALLER_SHA256}\n`);
  writeFileSync(
    files.prResult,
    overrides.prResult ??
      JSON.stringify({
        action: "create-pr",
        branch: "release/latest-json-v1.6.0",
        prNumber: 42,
        prUrl: "https://github.com/veb898-cyber/VoidLauncher/pull/42",
        committed: true,
        dryRun: false,
        manifest: {
          version: VERSION,
          url: MANIFEST.platforms["windows-x86_64"].url,
          signature: SIGNATURE,
        },
      }),
  );
  return { dir, files, cleanup: () => rmSync(dir, { recursive: true, force: true }) };
}

function publishOptions(fake, workspace, overrides = {}) {
  return {
    repo: REPO,
    tag: TAG,
    releaseId: 777,
    installer: INSTALLER,
    expectedAssets: [MSI],
    manifestPath: workspace.files.manifest,
    signaturePath: workspace.files.signature,
    sha256Path: workspace.files.sha256,
    prResultPath: workspace.files.prResult,
    token: TOKEN,
    fetchImpl: fake.fetch.bind(fake),
    log: () => {},
    ...overrides,
  };
}

test("preconditions allow no release or an existing draft", async () => {
  const empty = new FakeGitHub({ releases: [] });
  assert.deepEqual(
    await assertSafeReleasePreconditions({
      repo: REPO,
      tag: TAG,
      token: TOKEN,
      fetchImpl: empty.fetch.bind(empty),
      log: () => {},
    }),
    { existingDraftId: null },
  );
  assert.deepEqual(empty.mutations, []);

  const draft = new FakeGitHub({
    releases: [{ id: 777, tag_name: TAG, draft: true }],
  });
  assert.deepEqual(
    await assertSafeReleasePreconditions({
      repo: REPO,
      tag: TAG,
      token: TOKEN,
      fetchImpl: draft.fetch.bind(draft),
      log: () => {},
    }),
    { existingDraftId: 777 },
  );
  assert.deepEqual(draft.mutations, []);
});

test("preconditions refuse to touch an existing published release or duplicate drafts", async () => {
  const published = new FakeGitHub({
    releases: [{ id: 777, tag_name: TAG, draft: false }],
  });
  await assert.rejects(
    assertSafeReleasePreconditions({
      repo: REPO,
      tag: TAG,
      token: TOKEN,
      fetchImpl: published.fetch.bind(published),
    }),
    /Published release already exists/,
  );
  assert.deepEqual(published.mutations, []);

  const duplicateDrafts = new FakeGitHub({
    releases: [
      { id: 1, tag_name: TAG, draft: true },
      { id: 2, tag_name: TAG, draft: true },
    ],
  });
  await assert.rejects(
    assertSafeReleasePreconditions({
      repo: REPO,
      tag: TAG,
      token: TOKEN,
      fetchImpl: duplicateDrafts.fetch.bind(duplicateDrafts),
    }),
    /Multiple draft releases/,
  );
  assert.deepEqual(duplicateDrafts.mutations, []);
});

test("downloads and verifies the installer from the draft release by id", async () => {
  const fake = new FakeGitHub({ assets: standardAssets() });
  const dir = mkdtempSync(join(tmpdir(), "vl-release-download-"));
  try {
    const output = join(dir, "installer.exe");
    const result = await downloadDraftAsset({
      repo: REPO,
      tag: TAG,
      releaseId: 777,
      assetName: INSTALLER,
      outputPath: output,
      token: TOKEN,
      fetchImpl: fake.fetch.bind(fake),
      log: () => {},
    });
    assert.equal(result.sha256, INSTALLER_SHA256);
    assert.equal(result.size, INSTALLER_BYTES.length);
    assert.deepEqual(readFileSync(output), INSTALLER_BYTES);
    assert.deepEqual(fake.mutations, []);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("download refuses non-draft releases, missing assets and digest mismatches", async () => {
  const dir = mkdtempSync(join(tmpdir(), "vl-release-download-fail-"));
  try {
    const output = join(dir, "installer.exe");
    const cases = [
      [
        new FakeGitHub({ draft: { draft: false }, assets: standardAssets() }),
        /not a draft/,
      ],
      [
        new FakeGitHub({ draft: { tag_name: "v1.5.0" }, assets: standardAssets() }),
        /does not match/,
      ],
      [new FakeGitHub({ assets: [] }), /is missing/],
      [
        new FakeGitHub({
          assets: [{ ...standardAssets()[0], digest: `sha256:${"0".repeat(64)}` }],
        }),
        /does not match its GitHub release digest/,
      ],
      [
        new FakeGitHub({
          assets: [{ ...standardAssets()[0], digest: null }],
        }),
        /no verifiable SHA-256 digest/,
      ],
    ];
    for (const [fake, pattern] of cases) {
      await assert.rejects(
        downloadDraftAsset({
          repo: REPO,
          tag: TAG,
          releaseId: 777,
          assetName: INSTALLER,
          outputPath: output,
          token: TOKEN,
          fetchImpl: fake.fetch.bind(fake),
          log: () => {},
        }),
        pattern,
      );
      assert.equal(existsSync(output), false);
      assert.deepEqual(fake.mutations, []);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("publishes the draft only after release, manifest, installer hash and PR checks", async () => {
  const fake = new FakeGitHub({
    draft: { draft: true },
    assets: standardAssets(),
    pull: { number: 42 },
  });
  const workspace = makeWorkspace();
  try {
    const logs = [];
    const result = await publishDraftRelease(
      publishOptions(fake, workspace, { log: (line) => logs.push(line) }),
    );
    assert.equal(result.action, "published");
    assert.equal(result.releaseId, 777);
    assert.equal(result.prNumber, 42);
    assert.deepEqual(fake.mutations, [
      {
        method: "PATCH",
        path: `/repos/${REPO}/releases/777`,
        body: { draft: false, prerelease: false, make_latest: "true" },
      },
    ]);
    assert.equal(fake.release().draft, false);
    for (const line of logs) assert.ok(!line.includes(TOKEN));
  } finally {
    workspace.cleanup();
  }
});

test("publish accepts main-already-current without an open PR only after reading main", async () => {
  const fake = new FakeGitHub({
    draft: { draft: true },
    assets: standardAssets(),
    pull: false,
  });
  const workspace = makeWorkspace({
    prResult: JSON.stringify({
      action: "skip",
      reason: "main-already-current",
      branch: "release/latest-json-v1.6.0",
      prNumber: null,
      prUrl: null,
      manifest: {
        version: VERSION,
        url: MANIFEST.platforms["windows-x86_64"].url,
        signature: SIGNATURE,
      },
    }),
  });
  try {
    const result = await publishDraftRelease(publishOptions(fake, workspace));
    assert.equal(result.action, "published");
    assert.equal(result.prNumber, null);
    assert.ok(
      fake.requests.some(
        (request) =>
          request.method === "GET" &&
          request.url === `https://api.github.com/repos/${REPO}/contents/latest.json?ref=main`,
      ),
    );
  } finally {
    workspace.cleanup();
  }
});

test("publish failures never PATCH the draft release public", async () => {
  const scenarios = [
    {
      name: "wrong signature file",
      fake: new FakeGitHub({ assets: standardAssets() }),
      workspace: () => makeWorkspace({ signature: `${Buffer.from("other".repeat(20)).toString("base64")}\n` }),
      pattern: /signature/i,
    },
    {
      name: "hash mismatch between signed installer and draft asset",
      fake: new FakeGitHub({ assets: standardAssets() }),
      workspace: () => makeWorkspace({ sha256: `${"a".repeat(64)}\n` }),
      pattern: /digest does not match the signed installer/,
    },
    {
      name: "missing expected MSI asset",
      fake: new FakeGitHub({
        assets: standardAssets().filter((asset) => asset.name !== MSI),
      }),
      workspace: () => makeWorkspace(),
      pattern: /Expected release asset.*msi/i,
    },
    {
      name: "manifest identity mismatch in PR result",
      fake: new FakeGitHub({ assets: standardAssets() }),
      workspace: () =>
        makeWorkspace({
          prResult: JSON.stringify({
            action: "create-pr",
            branch: "release/latest-json-v1.6.0",
            prNumber: 42,
            manifest: {
              version: VERSION,
              url: MANIFEST.platforms["windows-x86_64"].url,
              signature: "different-signature",
            },
          }),
        }),
      pattern: /PR result manifest does not match/,
    },
    {
      name: "PR targets another branch",
      fake: new FakeGitHub({
        assets: standardAssets(),
        pull: { base: { ref: "release" } },
      }),
      workspace: () => makeWorkspace(),
      pattern: /does not target main/,
    },
    {
      name: "PR contains unrelated files",
      fake: new FakeGitHub({
        assets: standardAssets(),
        pullFiles: [{ filename: "latest.json" }, { filename: "src-tauri/src/main.rs" }],
      }),
      workspace: () => makeWorkspace(),
      pattern: /must change only latest\.json/,
    },
    {
      name: "PR branch manifest differs",
      fake: new FakeGitHub({ assets: standardAssets() }),
      workspace: () => makeWorkspace(),
      pattern: /Release PR branch latest\.json does not match/,
      mutateFake: (fake) => {
        fake.branchManifest = serializeManifest(
          buildManifest({
            tag: TAG,
            repository: REPO,
            installer: INSTALLER,
            signature: Buffer.from("other signature ".repeat(8)).toString("base64"),
            notes: `Release ${TAG}`,
            pubDate: "2026-12-21T00:00:00Z",
          }),
        );
      },
    },
    {
      name: "draft release was already published",
      fake: new FakeGitHub({ draft: { draft: false }, assets: standardAssets() }),
      workspace: () => makeWorkspace(),
      pattern: /not a draft/,
      expectDraft: false,
    },
    {
      name: "GitHub PATCH failure",
      fake: new FakeGitHub({
        assets: standardAssets(),
        patchError: "temporary API failure",
      }),
      workspace: () => makeWorkspace(),
      pattern: /temporary API failure/,
    },
  ];

  for (const scenario of scenarios) {
    if (scenario.mutateFake) scenario.mutateFake(scenario.fake);
    const workspace = scenario.workspace();
    try {
      await assert.rejects(
        publishDraftRelease(publishOptions(scenario.fake, workspace)),
        scenario.pattern,
        scenario.name,
      );
      const published = scenario.fake.mutations.some(
        (mutation) =>
          mutation.method === "PATCH" &&
          mutation.body?.draft === false,
      );
      assert.equal(
        published,
        false,
        `${scenario.name}: draft must not be published`,
      );
      assert.equal(
        scenario.fake.release().draft,
        scenario.expectDraft ?? true,
        `${scenario.name}: release draft state must not change unexpectedly`,
      );
    } finally {
      workspace.cleanup();
    }
  }
});

test("a failed publication keeps the draft and a rerun publishes the same release", async () => {
  const fake = new FakeGitHub({
    draft: { draft: true },
    assets: standardAssets(),
    pull: { number: 42 },
    patchError: "temporary API failure",
  });
  const workspace = makeWorkspace();
  try {
    await assert.rejects(
      publishDraftRelease(publishOptions(fake, workspace)),
      /temporary API failure/,
    );
    assert.equal(fake.release().draft, true);
    assert.deepEqual(fake.mutations, []);

    fake.patchError = null;
    const result = await publishDraftRelease(publishOptions(fake, workspace));
    assert.equal(result.action, "published");
    assert.equal(result.releaseId, 777);
    assert.equal(fake.release().draft, false);
    assert.equal(fake.mutations.length, 1);
    assert.equal(fake.mutations[0].body.draft, false);
  } finally {
    workspace.cleanup();
  }
});

test("release-draft requires a token and only talks to the GitHub HTTPS API", async () => {
  const fake = new FakeGitHub({
    assets: standardAssets(),
    pull: { number: 42 },
  });
  const workspace = makeWorkspace();
  try {
    await assert.rejects(
      publishDraftRelease(publishOptions(fake, workspace, { token: "" })),
      /GH_TOKEN is not set/,
    );
    assert.deepEqual(fake.requests, []);
    await publishDraftRelease(publishOptions(fake, workspace));
    assert.ok(fake.requests.length > 0);
    for (const request of fake.requests) {
      assert.ok(request.url.startsWith("https://api.github.com/"), request.url);
    }
  } finally {
    workspace.cleanup();
  }
});
