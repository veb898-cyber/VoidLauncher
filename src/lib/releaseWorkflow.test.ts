import { describe, expect, it } from 'vitest';
import workflow from '../../.github/workflows/publish.yml?raw';
import ciWorkflow from '../../.github/workflows/ci.yml?raw';
import e2eWorkflow from '../../.github/workflows/e2e.yml?raw';
import smokeWorkflow from '../../.github/workflows/smoke.yml?raw';

/**
 * Static regression checks for the release workflow. These do not run the
 * release (that requires secrets and a tag), but they lock in the properties
 * that previously made publishes fail or leak:
 *   - `latest.json` must be published through a PR, never pushed to `main`;
 *   - the release is draft-first, and the public publish step is last;
 *   - the signing, minisign verification, manifest validation and updater PR
 *     all happen before the draft release can become public;
 *   - the PR branch/PR must be created with a minimally scoped App token;
 *   - the token may only be requested after the installer was signed;
 *   - the tag must match every version file before anything is built;
 *   - the signing key must never be echoed (no `set -x`).
 */

const stepNames = [...workflow.matchAll(/^ {6}- name:\s*(.+)$/gm)].map(
  (match) => match[1].trim(),
);

function stepIndex(name: string): number {
  const index = stepNames.indexOf(name);
  expect(index, `missing workflow step: ${name}`).toBeGreaterThanOrEqual(0);
  return index;
}

function stepText(name: string): string {
  const index = stepIndex(name);
  const start = workflow.indexOf(`      - name: ${name}`, 0);
  expect(start, `missing step declaration: ${name}`).toBeGreaterThanOrEqual(0);
  const nextName = stepNames[index + 1];
  const end = nextName
    ? workflow.indexOf(`      - name: ${nextName}`, start + 1)
    : workflow.length;
  expect(end, `missing boundary after step: ${name}`).toBeGreaterThan(start);
  return workflow.slice(start, end);
}

describe('release workflow', () => {
  it('publishes latest.json through a pull request instead of pushing to main', () => {
    expect(workflow).not.toContain('git push');
    expect(workflow).not.toContain('HEAD:main');
    expect(workflow).not.toContain('refs/heads/main');
    expect(workflow).not.toContain('--force');
    expect(workflow).not.toMatch(/\bgh\s+pr\s+merge\b/);
    expect(workflow).not.toMatch(/auto[_-]?merge/i);
    expect(workflow).not.toMatch(/pulls\/[^\s"']*\/merge/);
    expect(workflow).toContain('release/latest-json-v');
    expect(workflow).toContain('publish-latest-json.mjs');
  });

  it('creates a minimally scoped GitHub App token after signing and publishes the verified draft last', () => {
    expect(workflow).toMatch(
      /actions\/create-github-app-token@[0-9a-f]{40} # v3\.3\.0/,
    );
    expect(workflow).toContain('secrets.RELEASE_APP_ID');
    expect(workflow).toContain('secrets.RELEASE_APP_PRIVATE_KEY');
    expect(workflow).toContain('permission-contents: write');
    expect(workflow).toContain('permission-pull-requests: write');

    expect(stepNames.length).toBeGreaterThan(0);
    expect(new Set(stepNames).size).toBe(stepNames.length);

    const buildIndex = stepIndex('Build Tauri app (draft release)');
    const signingIndex = stepIndex('Sign installer and validate updater manifest');
    const tokenIndex = stepIndex('Create GitHub App token for release PR');
    const prIndex = stepIndex('Prepare updater manifest PR');
    const publishIndex = stepIndex('Publish draft release');

    expect(buildIndex).toBeLessThan(signingIndex);
    expect(signingIndex).toBeLessThan(tokenIndex);
    expect(tokenIndex).toBeLessThan(prIndex);
    expect(prIndex).toBeLessThan(publishIndex);
    expect(publishIndex).toBe(stepNames.length - 1);

    const buildStep = stepText('Build Tauri app (draft release)');
    expect(buildStep).toContain('releaseDraft: true');
    expect(buildStep).toContain('includeUpdaterJson: false');
    expect(buildStep).toContain('prerelease: false');
    expect(workflow).not.toMatch(/releaseDraft:\s*false/);
    expect(workflow).not.toMatch(/includeUpdaterJson:\s*true/);

    const signingStep = stepText('Sign installer and validate updater manifest');
    expect(signingStep).toContain(
      'RELEASE_ID: ${{ steps.build-release.outputs.releaseId }}',
    );
    const downloadAt = signingStep.indexOf('release-draft.mjs download-asset');
    const signAt = signingStep.indexOf('tauri signer sign installer.exe');
    const signatureAt = signingStep.indexOf('test -s installer.exe.sig');
    const generateAt = signingStep.indexOf('latest-json.mjs generate');
    const validateAt = signingStep.indexOf('latest-json.mjs validate');
    expect(downloadAt).toBeGreaterThanOrEqual(0);
    expect(signAt).toBeGreaterThan(downloadAt);
    expect(signatureAt).toBeGreaterThan(signAt);
    expect(generateAt).toBeGreaterThan(signatureAt);
    expect(validateAt).toBeGreaterThan(generateAt);

    const validateCommand = signingStep.slice(validateAt);
    expect(validateCommand).toContain('--file latest.json');
    expect(validateCommand).toContain('--tag "$TAG"');
    expect(validateCommand).toContain('--repository "$REPOSITORY"');
    expect(validateCommand).toContain('--installer "$INSTALLER"');
    expect(validateCommand).toContain('--signature-file installer.exe.sig');
    expect(validateCommand).toContain('--installer-file installer.exe');
    expect(validateCommand).toContain('--tauri-config src-tauri/tauri.conf.json');

    const prStep = stepText('Prepare updater manifest PR');
    expect(prStep).toContain('publish-latest-json.mjs');
    expect(prStep).toContain('--result-file release-pr-result.json');
    expect(prStep).toContain(
      'GH_TOKEN: ${{ steps.release-app-token.outputs.token }}',
    );

    const publishStep = stepText('Publish draft release');
    expect(publishStep).toContain('release-draft.mjs publish');
    expect(publishStep).toContain(
      'RELEASE_ID: ${{ steps.build-release.outputs.releaseId }}',
    );
    expect(publishStep).toContain('--manifest latest.json');
    expect(publishStep).toContain('--signature-file installer.exe.sig');
    expect(publishStep).toContain('--sha256-file installer.sha256');
    expect(publishStep).toContain('--pr-result release-pr-result.json');
    expect(publishStep).toContain(
      '--expected-asset "VoidLauncher_${TAG_NO_V}_x64_en-US.msi"',
    );
  });

  it('pins every external action to a full commit SHA', () => {
    for (const source of [workflow, ciWorkflow, e2eWorkflow, smokeWorkflow]) {
      const refs = [...source.matchAll(/uses:\s*([^\s#]+)/g)].map((match) => match[1]);
      expect(refs.length).toBeGreaterThan(0);
      for (const ref of refs) {
        expect(ref).toMatch(/@[0-9a-f]{40}$/);
      }
    }
  });

  it('verifies that the tag matches every project version', () => {
    expect(workflow).toContain("require('./package.json').version");
    expect(workflow).toContain("require('./src-tauri/tauri.conf.json').version");
    expect(workflow).toContain('src-tauri/Cargo.toml');
    expect(workflow).toContain('does not match the project version');
  });

  it('never enables shell tracing or echoes the signing key', () => {
    expect(workflow).not.toContain('set -x');
    expect(workflow).not.toContain('echo "$TAURI_SIGNING_PRIVATE_KEY"');
    expect(workflow).toContain('Do NOT use -x here');
  });
});
