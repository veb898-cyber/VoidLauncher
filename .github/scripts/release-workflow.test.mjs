import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const publish = readFileSync(
  new URL("../workflows/publish.yml", import.meta.url),
  "utf8",
);
const ci = readFileSync(new URL("../workflows/ci.yml", import.meta.url), "utf8");
const e2e = readFileSync(new URL("../workflows/e2e.yml", import.meta.url), "utf8");
const smoke = readFileSync(new URL("../workflows/smoke.yml", import.meta.url), "utf8");
const publishScript = readFileSync(
  new URL("./publish-latest-json.mjs", import.meta.url),
  "utf8",
);
const manifestScript = readFileSync(
  new URL("./latest-json.mjs", import.meta.url),
  "utf8",
);
const draftScript = readFileSync(
  new URL("./release-draft.mjs", import.meta.url),
  "utf8",
);

function parseMapping(stepText, key) {
  const escaped = key.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = stepText.match(
    new RegExp(`^ {8}${escaped}:\\n((?: {10}.*\\n?)*)`, "m"),
  );
  if (!match) return {};
  const result = {};
  for (const line of match[1].split(/\r?\n/)) {
    const entry = line.match(/^ {10}([\w-]+):\s*(.*)$/);
    if (entry) {
      result[entry[1]] = entry[2].trim().replace(/^"(.*)"$/, "$1");
    }
  }
  return result;
}

function parsePublishSteps(workflow) {
  const lines = workflow.split(/\r?\n/);
  const stepsIndex = lines.findIndex((line) => line.trim() === "steps:");
  assert.ok(stepsIndex >= 0, "publish.yml must contain steps");
  const steps = [];
  let current = null;
  for (let i = stepsIndex + 1; i < lines.length; i += 1) {
    const line = lines[i];
    if (/^ {0,4}\S/.test(line) && line.trim() !== "") {
      break;
    }
    if (/^ {6}- /.test(line)) {
      if (current) steps.push(current);
      current = { raw: [line] };
      continue;
    }
    if (current) current.raw.push(line);
  }
  if (current) steps.push(current);
  return steps.map((step, index) => {
    const text = step.raw.join("\n");
    const name = (text.match(/^ {6}- name:\s*(.+)$/m) ?? [])[1]?.trim() ?? "";
    const uses = (text.match(/^ {8}uses:\s*(\S+)/m) ?? [])[1] ?? null;
    const id = (text.match(/^ {8}id:\s*(\S+)/m) ?? [])[1] ?? null;
    let run = "";
    const lines = text.split(/\r?\n/);
    const runLineIndex = lines.findIndex((line) => /^ {8}run:/.test(line));
    if (runLineIndex >= 0) {
      const first = lines[runLineIndex].replace(/^ {8}run:\s*/, "");
      if (first !== "" && first !== "|" && first !== "|-" && first !== "|+") {
        run = first;
      } else {
        const runLines = [];
        for (let i = runLineIndex + 1; i < lines.length; i += 1) {
          if (lines[i].trim() === "" || /^ {10}/.test(lines[i])) {
            runLines.push(lines[i]);
          } else {
            break;
          }
        }
        run = runLines.join("\n");
      }
    }
    const hasIf = /^ {8}if:/m.test(text);
    const hasContinueOnError = /^ {8}continue-on-error:/m.test(text);
    return {
      index,
      name: name.replace(/^"(.*)"$/, "$1"),
      uses,
      id,
      run,
      env: parseMapping(text, "env"),
      with: parseMapping(text, "with"),
      hasIf,
      hasContinueOnError,
      text,
    };
  });
}

const steps = parsePublishSteps(publish);
const stepIndex = (name) => {
  const index = steps.findIndex((step) => step.name === name);
  assert.ok(index >= 0, `missing publish step: ${name}`);
  return index;
};
const stepByName = (name) => steps[stepIndex(name)];

test("release workflow never pushes to main", () => {
  assert.ok(!publish.includes("git push"), "git push must be gone entirely");
  assert.ok(!publish.includes("HEAD:main"));
  assert.ok(!publish.includes("refs/heads/main"));
  assert.ok(!publish.includes("--force"));
  assert.ok(!publish.includes("push origin"));
});

test("release workflow uses the GitHub App token with minimal permissions", () => {
  assert.match(
    publish,
    /actions\/create-github-app-token@[0-9a-f]{40} # v3\.3\.0/,
  );
  assert.match(publish, /app-id:\s*\$\{\{\s*secrets\.RELEASE_APP_ID\s*\}\}/);
  assert.match(
    publish,
    /private-key:\s*\$\{\{\s*secrets\.RELEASE_APP_PRIVATE_KEY\s*\}\}/,
  );
  assert.match(publish, /permission-contents:\s*write/);
  assert.match(publish, /permission-pull-requests:\s*write/);
  assert.match(publish, /check-release-app-secrets\.mjs/);
  assert.match(publish, /publish-latest-json\.mjs/);
  assert.match(publish, /release\/latest-json-v/);
  assert.match(publish, /^permissions:\n  contents: write\n/m);
  assert.ok(!publish.includes("write-all"));
  assert.ok(!/^permissions:\n(?:  (?!contents:).*\n)/m.test(publish));
});

test("all external workflow actions are pinned to full commit SHAs", () => {
  for (const [name, source] of [
    ["publish", publish],
    ["ci", ci],
    ["e2e", e2e],
    ["smoke", smoke],
  ]) {
    const refs = [...source.matchAll(/uses:\s*([^\s#]+)/g)].map((m) => m[1]);
    assert.ok(refs.length > 0, `${name} must contain actions`);
    for (const ref of refs) {
      assert.match(ref, /@[0-9a-f]{40}$/, `${name} has a floating action: ${ref}`);
    }
  }
});

test("publish steps execute in draft-first order and the publication step is last", () => {
  const expectedOrder = [
    "Checkout repository",
    "Setup Node.js",
    "Install Rust stable",
    "Rust cache",
    "Install frontend dependencies",
    "Verify tag matches project version",
    "Check release secrets",
    "Check draft release preconditions",
    "Build Tauri app (draft release)",
    "Sign installer and validate updater manifest",
    "Create GitHub App token for release PR",
    "Prepare updater manifest PR",
    "Publish draft release",
  ];
  assert.deepEqual(
    steps.map((step) => step.name),
    expectedOrder,
    "publish.yml step order must match the draft-first release sequence",
  );
  assert.equal(
    stepIndex("Publish draft release"),
    steps.length - 1,
    "nothing may run after draft publication",
  );
  for (const step of steps) {
    assert.equal(step.hasIf, false, `${step.name} must not bypass dependency ordering`);
    assert.equal(
      step.hasContinueOnError,
      false,
      `${step.name} must not continue after failure`,
    );
  }
});

test("release secrets and preconditions are checked before the build", () => {
  const secrets = stepByName("Check release secrets");
  assert.equal(secrets.run.trim(), "node .github/scripts/check-release-app-secrets.mjs");
  for (const name of [
    "RELEASE_APP_ID",
    "RELEASE_APP_PRIVATE_KEY",
    "TAURI_SIGNING_PRIVATE_KEY",
    "TAURI_SIGNING_PRIVATE_KEY_PASSWORD",
  ]) {
    assert.equal(secrets.env[name], `\${{ secrets.${name} }}`, name);
  }

  const preconditions = stepByName("Check draft release preconditions");
  assert.match(preconditions.run, /release-draft\.mjs check-preconditions/);
  assert.match(preconditions.run, /--repo "\$REPOSITORY"/);
  assert.match(preconditions.run, /--tag "\$TAG"/);
  assert.equal(preconditions.env.GH_TOKEN, "${{ secrets.GITHUB_TOKEN }}");
  assert.ok(stepIndex("Check release secrets") > stepIndex("Verify tag matches project version"));
  assert.ok(
    stepIndex("Check draft release preconditions") > stepIndex("Check release secrets"),
  );
  assert.ok(
    stepIndex("Build Tauri app (draft release)") >
      stepIndex("Check draft release preconditions"),
  );
});

test("tauri-action creates a draft release and never generates the updater manifest", () => {
  const build = stepByName("Build Tauri app (draft release)");
  assert.equal(build.id, "build-release");
  assert.match(
    build.uses,
    /^tauri-apps\/tauri-action@[0-9a-f]{40}$/,
  );
  assert.equal(build.with.releaseDraft, "true");
  assert.equal(build.with.prerelease, "false");
  assert.equal(build.with.includeUpdaterJson, "false");
  assert.equal(build.with.tagName, "${{ github.ref_name }}");
  assert.ok(
    !/releaseDraft:\s*false/.test(publish),
    "releaseDraft must never be false",
  );
});

test("signing, signature verification and manifest validation happen before the token and PR", () => {
  const build = stepByName("Build Tauri app (draft release)");
  const sign = stepByName("Sign installer and validate updater manifest");
  const token = stepByName("Create GitHub App token for release PR");
  const pr = stepByName("Prepare updater manifest PR");
  const publishStep = stepByName("Publish draft release");

  assert.equal(sign.env.RELEASE_ID, "${{ steps.build-release.outputs.releaseId }}");
  assert.match(sign.run, /release-draft\.mjs download-asset/);
  assert.match(sign.run, /tauri signer sign installer\.exe/);
  assert.match(sign.run, /test -s installer\.exe\.sig/);
  assert.match(sign.run, /latest-json\.mjs generate/);
  assert.match(sign.run, /latest-json\.mjs validate/);
  assert.match(sign.run, /--signature-file installer\.exe\.sig/);
  assert.match(sign.run, /--installer-file installer\.exe/);
  assert.match(sign.run, /--tauri-config src-tauri\/tauri\.conf\.json/);
  assert.ok(!sign.run.includes("tauri signer verify"), "Tauri CLI has no signer verify command");

  const downloadAt = sign.run.indexOf("release-draft.mjs download-asset");
  const signAt = sign.run.indexOf("tauri signer sign installer.exe");
  const sigCheckAt = sign.run.indexOf("test -s installer.exe.sig");
  const generateAt = sign.run.indexOf("latest-json.mjs generate");
  const validateAt = sign.run.indexOf("latest-json.mjs validate");
  assert.ok(downloadAt >= 0 && downloadAt < signAt);
  assert.ok(signAt < sigCheckAt);
  assert.ok(sigCheckAt < generateAt);
  assert.ok(generateAt < validateAt);
  assert.ok(build.index < sign.index);
  assert.ok(sign.index < token.index);
  assert.ok(token.index < pr.index);
  assert.ok(pr.index < publishStep.index);
});

test("updater PR step receives the App token, writes the result and leaves merge manual", () => {
  const token = stepByName("Create GitHub App token for release PR");
  const pr = stepByName("Prepare updater manifest PR");
  assert.equal(pr.env.GH_TOKEN, "${{ steps.release-app-token.outputs.token }}");
  assert.match(pr.run, /publish-latest-json\.mjs/);
  assert.match(pr.run, /--result-file release-pr-result\.json/);
  assert.match(pr.run, /--forbid-env GH_TOKEN,TAURI_SIGNING_PRIVATE_KEY/);
  assert.ok(token.index < pr.index);

  assert.ok(!publish.includes("gh pr merge"));
  assert.ok(!publish.includes("/merge"));
  assert.ok(!publishScript.includes("/merge"));
  assert.ok(!publishScript.includes("auto_merge"));
  assert.ok(!publishScript.includes("mergePull"));
});

test("the final step verifies the draft and publishes it only after all checks", () => {
  const publishStep = stepByName("Publish draft release");
  assert.equal(publishStep.env.RELEASE_ID, "${{ steps.build-release.outputs.releaseId }}");
  assert.equal(publishStep.env.GH_TOKEN, "${{ secrets.GITHUB_TOKEN }}");
  assert.match(publishStep.run, /release-draft\.mjs publish/);
  assert.match(publishStep.run, /--release-id "\$RELEASE_ID"/);
  assert.match(publishStep.run, /--manifest latest\.json/);
  assert.match(publishStep.run, /--signature-file installer\.exe\.sig/);
  assert.match(publishStep.run, /--sha256-file installer\.sha256/);
  assert.match(publishStep.run, /--pr-result release-pr-result\.json/);
  assert.match(publishStep.run, /--expected-asset "VoidLauncher_/);
  assert.match(publishStep.run, /--forbid-env GH_TOKEN,TAURI_SIGNING_PRIVATE_KEY/);
  assert.ok(!publishStep.run.includes("PREPARE"));
});

test("release workflow does not echo private material", () => {
  assert.ok(!/echo[^\n]*RELEASE_APP_PRIVATE_KEY/.test(publish));
  assert.ok(
    !/\becho[^\n]*\$\{?(?:TAURI_SIGNING_PRIVATE_KEY|TAURI_SIGNING_PRIVATE_KEY_PASSWORD|RELEASE_APP_PRIVATE_KEY|KEY_FOR_CLI)\b/.test(
      publish,
    ),
  );
  assert.ok(!/set\s+-[a-z]*x/.test(publish), "do not enable shell xtrace");
  assert.ok(!/\bghp_[A-Za-z0-9]{20,}/.test(publish));
  assert.ok(!/\bgithub_pat_[A-Za-z0-9_]{20,}/.test(publish));
  assert.ok(!/\bgh[pousr]_[A-Za-z0-9]{20,}/.test(draftScript));
  assert.ok(!/\bgithub_pat_[A-Za-z0-9_]{20,}/.test(draftScript));
});

test("draft publishing script never creates or reuses public assets before verification", () => {
  assert.match(draftScript, /draft !== true/);
  assert.match(draftScript, /refusing to modify or republish/);
  assert.match(draftScript, /method: "PATCH"/);
  assert.match(draftScript, /draft: false, prerelease: false, make_latest: "true"/);
  assert.ok(
    draftScript.indexOf("await verifyPrResult(") <
      draftScript.indexOf('method: "PATCH"'),
    "PR verification must precede the draft publish PATCH",
  );
  assert.ok(
    draftScript.indexOf("for (const name of expectedNames)") <
      draftScript.indexOf('method: "PATCH"'),
    "asset verification must precede the draft publish PATCH",
  );
  assert.ok(!draftScript.includes("git push"));
  assert.ok(!draftScript.includes("--force"));
});

test("modeled workflow execution never exposes a release when a pre-publish stage fails", () => {
  // Derive the release-affecting stages from the parsed workflow steps. Each
  // stage models its observable effect on a fake release; GitHub Actions only
  // runs later steps when earlier steps succeed (verified above).
  const stageActions = new Map([
    ["Verify tag matches project version", (state) => state],
    ["Check release secrets", (state) => state],
    ["Check draft release preconditions", (state) => state],
    [
      "Build Tauri app (draft release)",
      (state) => ({ ...state, draft: true, assets: true }),
    ],
    [
      "Sign installer and validate updater manifest",
      (state) => {
        if (!state.draft || !state.assets) throw new Error("missing draft assets");
        return { ...state, signed: true, manifestValid: true };
      },
    ],
    ["Create GitHub App token for release PR", (state) => state],
    [
      "Prepare updater manifest PR",
      (state) => {
        if (!state.signed || !state.manifestValid) throw new Error("unsigned manifest");
        return { ...state, pr: true };
      },
    ],
    [
      "Publish draft release",
      (state) => {
        if (
          !state.draft ||
          !state.assets ||
          !state.signed ||
          !state.manifestValid ||
          !state.pr
        ) {
          throw new Error("publication preconditions were not met");
        }
        return { ...state, draft: false, published: true };
      },
    ],
  ]);
  const releaseStages = steps.filter((step) => stageActions.has(step.name));
  assert.deepEqual(
    releaseStages.map((step) => step.name),
    [...stageActions.keys()],
    "parsed release stages must match the modeled execution order",
  );

  const runModel = (failAtName) => {
    let state = {
      draft: false,
      assets: false,
      signed: false,
      manifestValid: false,
      pr: false,
      published: false,
    };
    for (const step of releaseStages) {
      if (step.name === failAtName) break;
      state = stageActions.get(step.name)(state);
    }
    return state;
  };

  const failures = {
    "Verify tag matches project version": { draft: false, published: false },
    "Check release secrets": { draft: false, published: false },
    "Check draft release preconditions": { draft: false, published: false },
    "Build Tauri app (draft release)": { draft: false, published: false },
    "Sign installer and validate updater manifest": {
      draft: true,
      signed: false,
      manifestValid: false,
      published: false,
    },
    "Create GitHub App token for release PR": {
      draft: true,
      signed: true,
      manifestValid: true,
      pr: false,
      published: false,
    },
    "Prepare updater manifest PR": {
      draft: true,
      signed: true,
      manifestValid: true,
      pr: false,
      published: false,
    },
    "Publish draft release": {
      draft: true,
      signed: true,
      manifestValid: true,
      pr: true,
      published: false,
    },
  };
  for (const [failurePoint, expected] of Object.entries(failures)) {
    const state = runModel(failurePoint);
    for (const [key, value] of Object.entries(expected)) {
      assert.equal(state[key], value, `${failurePoint}: ${key}`);
    }
    assert.equal(state.published, false, `${failurePoint} must not publish`);
  }
  const success = runModel(null);
  assert.equal(success.published, true);
  assert.equal(success.draft, false);
});

test("manifest script supports generation, validation, and dry-run", () => {
  assert.match(manifestScript, /export function buildManifest/);
  assert.match(manifestScript, /export function validateManifest/);
  assert.match(manifestScript, /export function verifyUpdaterSignatureFiles/);
  assert.match(manifestScript, /--dry-run|\["dry-run"\]/);
  assert.match(publishScript, /dryRun/);
  assert.match(publishScript, /--dry-run|\["dry-run"\]/);
});

test("CI runs the release script tests", () => {
  assert.match(ci, /node --test/);
  for (const file of [
    "latest-json.test.mjs",
    "publish-latest-json.test.mjs",
    "check-release-app-secrets.test.mjs",
    "release-draft.test.mjs",
    "release-workflow.test.mjs",
  ]) {
    assert.ok(ci.includes(file), `CI must run ${file}`);
  }
});
