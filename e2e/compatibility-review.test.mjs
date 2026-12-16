import test from 'node:test';
import assert from 'node:assert/strict';
import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from 'node:fs';
import { join } from 'node:path';
import {
  fabricJar,
  modDescriptor,
  sha1,
  writeInstance,
} from './lib/fixtures.mjs';
import { createScenario } from './lib/scenario.mjs';
import { collectArtifacts, launchApp } from './lib/app.mjs';
import { installIpcBridge } from './lib/ipcBridge.mjs';

async function withApp(scenario, run) {
  let app;
  let failure = null;
  try {
    app = await launchApp({
      dataDir: scenario.dataDir,
      modrinthApi: scenario.provider.baseUrl,
      rootDir: scenario.root,
      artifactDir: scenario.artifactDir,
    });
    await app.cdp.waitFor(
      `document.body.innerText.includes(${JSON.stringify(scenario.instanceName)})`,
      30000,
      'instance card',
    );
    // The startup splash deliberately covers the first paint. Do not click a
    // card while its fading overlay still owns pointer events.
    await app.cdp.waitFor(
      "document.getElementById('splash') === null",
      10000,
      'startup splash to clear',
    );
    await run(app);
  } catch (error) {
    failure = error;
    if (app) {
      await app.cdp.screenshot(join(scenario.artifactDir, 'failure.png')).catch(() => {});
    }
    try {
      collectArtifacts({ dataDir: scenario.dataDir, artifactDir: scenario.artifactDir, app });
    } catch (artifactsError) {
      console.warn(`[e2e] could not collect failure artifacts: ${artifactsError?.message ?? artifactsError}`);
    }
    try {
      writeFileSync(join(scenario.artifactDir, 'provider.log'), scenario.provider.requests.join('\n'));
    } catch (providerLogError) {
      console.warn(`[e2e] could not write provider log: ${providerLogError?.message ?? providerLogError}`);
    }
    throw error;
  } finally {
    let stopError = null;
    try {
      await app?.stop();
    } catch (error) {
      stopError = error;
    }
    try {
      await scenario.cleanup();
    } catch (cleanupError) {
      if (!failure && !stopError) throw cleanupError;
      console.warn(`[e2e] cleanup failed: ${cleanupError?.message ?? cleanupError}`);
    }
    if (stopError) {
      if (failure) console.warn(`[e2e] app stop failed after test failure: ${stopError.message}`);
      else throw stopError;
    }
  }
}

async function openInstance(cdp, name) {
  await cdp.clickByText('.instance-card__open', name);
  await cdp.waitForTestId('content-check-updates', 30000);
}

async function waitForJar(modsDir, filename, timeoutMs = 20000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline && !existsSync(join(modsDir, filename))) {
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  assert.ok(existsSync(join(modsDir, filename)), `${filename} exists`);
}

function readSidecar(indexDir, stem) {
  return JSON.parse(readFileSync(join(indexDir, `${stem}.voidlauncher.json`), 'utf8'));
}

function assertNoStaging(modsDir) {
  assert.ok(!readdirSync(modsDir).some((name) => name.startsWith('.voidlauncher-install-')));
  assert.ok(!readdirSync(modsDir).some((name) => name.endsWith('.part')));
}

async function openFirstFindingDetails(cdp) {
  await cdp.clickTestId('compat-details-open');
  await cdp.waitForTestId('compatibility-finding-modal', 10000);
  await cdp.waitFor(
    `(() => {
      const el = document.querySelector('[data-testid="compatibility-finding-modal"]')?.closest('.modal');
      return !!el && getComputedStyle(el).opacity === '1';
    })()`,
    5000,
    'compatibility details animation to settle',
  );
  return cdp.evaluate(
    `(() => {
      const dialogs = [...document.querySelectorAll('[role="dialog"][aria-modal="true"]')];
      return dialogs[dialogs.length - 1]?.innerText ?? '';
    })()`,
  );
}

async function pressEscape(cdp) {
  const event = {
    key: 'Escape',
    code: 'Escape',
    windowsVirtualKeyCode: 27,
    nativeVirtualKeyCode: 27,
  };
  await cdp.send('Input.dispatchKeyEvent', { type: 'keyDown', ...event });
  await cdp.send('Input.dispatchKeyEvent', { type: 'keyUp', ...event });
}

async function waitForFindingModalClosed(cdp) {
  await cdp.waitFor(
    `!document.querySelector('[data-testid="compatibility-finding-modal"]')`,
    10000,
    'compatibility details to close',
  );
}

async function waitForCondition(check, timeoutMs, description) {
  const started = Date.now();
  let last;
  while (Date.now() - started < timeoutMs) {
    last = await check();
    if (last) return last;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`Timed out waiting for ${description}; last=${JSON.stringify(last)}`);
}

async function setInputValue(cdp, selector, value) {
  return cdp.evaluate(`(() => {
    const input = document.querySelector(${JSON.stringify(selector)});
    if (!input) return null;
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    setter.call(input, ${JSON.stringify(value)});
    input.dispatchEvent(new Event('input', { bubbles: true }));
    return input.value;
  })()`);
}

async function setPreviewTheme(cdp, theme) {
  await cdp.evaluate(`(() => {
    document.documentElement.setAttribute('data-theme', ${JSON.stringify(theme)});
    document.documentElement.setAttribute('data-lg-realistic', '1');
  })()`);
  // Let the theme transition settle before the screenshot.
  await cdp.evaluate(`new Promise((resolve) => setTimeout(() => resolve(true), 250))`);
}

async function captureThemeScreenshots(cdp, artifactDir, stem) {
  for (const theme of ['ember', 'lg']) {
    await setPreviewTheme(cdp, theme);
    await cdp.screenshot(join(artifactDir, `${stem}-${theme}.png`));
  }
  await setPreviewTheme(cdp, 'standard');
}

test('A: compatible update replaces the old jar and sidecar', { timeout: 120000 }, async () => {
  const scenario = await createScenario({ name: 'E2E A Compatible', artifactName: 'A-compatible' });
  const oldBytes = fabricJar(modDescriptor({ id: 'e2e_a', version: '1.0.0', name: 'E2E A' }));
  const newBytes = fabricJar(modDescriptor({ id: 'e2e_a', version: '2.0.0', name: 'E2E A' }));
  const newFile = scenario.provider.addFile('e2e-a-2.0.0.jar', newBytes);
  scenario.provider.setUpdate(sha1(oldBytes), scenario.provider.version({
    id: 'e2e_a_2', projectId: 'e2e_a', name: 'E2E A', versionNumber: '2.0.0', file: newFile,
  }));
  const instance = writeInstance(scenario.dataDir, {
    name: scenario.instanceName,
    mods: [{
      filename: 'e2e-a-1.0.0.jar', bytes: oldBytes, projectId: 'e2e_a',
      projectName: 'E2E A', versionId: 'e2e_a_1', versionNumber: '1.0.0',
    }],
  });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickTestId('content-check-updates');
    await cdp.waitForTestId('update-row-e2e-a-1.0.0.jar', 30000);
    await cdp.clickTestId('update-apply-e2e-a-1.0.0.jar');
    await cdp.waitForTestId('update-review', 30000);
    await cdp.waitFor(
      `document.querySelector('[data-testid="compatibility-review"]')?.dataset.status === 'clear'`,
      60000,
      'clear compatibility review',
    );
    const reviewText = await cdp.text('[data-testid="update-review"]');
    assert.match(reviewText, /1\.0\.0/);
    assert.match(reviewText, /2\.0\.0/);
    assert.match(reviewText, /No known compatibility problems found/);
    await cdp.clickTestId('update-review-apply');
    await cdp.waitFor(
      `!document.querySelector('[data-testid="update-review"]')`,
      60000,
      'review to close after update',
    );
    await waitForJar(instance.modsDir, 'e2e-a-2.0.0.jar');
    assert.ok(!existsSync(join(instance.modsDir, 'e2e-a-1.0.0.jar')), 'old jar removed');
    const sidecar = readSidecar(instance.indexDir, 'e2e-a-2.0.0');
    assert.equal(sidecar.version_id, 'e2e_a_2');
    assert.equal(sidecar.version_number, '2.0.0');
    assert.equal(sidecar.hash, sha1(newBytes));
    assert.equal(sha1(readFileSync(join(instance.modsDir, 'e2e-a-2.0.0.jar'))), sha1(newBytes));
    assertNoStaging(instance.modsDir);
  });
});

test('B: confirmed conflict blocks update until override', { timeout: 120000 }, async () => {
  const scenario = await createScenario({ name: 'E2E B Conflict', artifactName: 'B-conflict' });
  const oldBytes = fabricJar(modDescriptor({ id: 'e2e_b', version: '1.0.0', name: 'E2E B' }));
  const newBytes = fabricJar(modDescriptor({ id: 'e2e_b', version: '2.0.0', name: 'E2E B' }));
  const blockerBytes = fabricJar(modDescriptor({
    id: 'e2e_blocker', version: '1.0.0', name: 'E2E Blocker',
    breaks: { e2e_b: '*' },
  }));
  const newFile = scenario.provider.addFile('e2e-b-2.0.0.jar', newBytes);
  scenario.provider.setUpdate(sha1(oldBytes), scenario.provider.version({
    id: 'e2e_b_2', projectId: 'e2e_b', name: 'E2E B', versionNumber: '2.0.0', file: newFile,
  }));
  const instance = writeInstance(scenario.dataDir, {
    name: scenario.instanceName,
    mods: [
      {
        filename: 'e2e-b-1.0.0.jar', bytes: oldBytes, projectId: 'e2e_b',
        projectName: 'E2E B', versionId: 'e2e_b_1', versionNumber: '1.0.0',
      },
      {
        filename: 'e2e-blocker-1.0.0.jar', bytes: blockerBytes, projectId: 'e2e_blocker',
        projectName: 'E2E Blocker', versionId: 'e2e_blocker_1', versionNumber: '1.0.0',
      },
    ],
  });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickTestId('content-check-updates');
    await cdp.waitForTestId('update-row-e2e-b-1.0.0.jar', 30000);
    await cdp.clickTestId('update-apply-e2e-b-1.0.0.jar');
    await cdp.waitFor(
      `document.querySelector('[data-testid="compatibility-review"]')?.dataset.status === 'confirmed'`,
      60000,
      'confirmed compatibility review',
    );
    const issueText = await cdp.text('[data-testid="compat-issue"]');
    assert.match(issueText, /E2E Blocker/);
    const details = await openFirstFindingDetails(cdp);
    assert.match(details, /What was found\?/);
    assert.match(details, /Which mods are affected\?/);
    assert.match(details, /Why did this happen\?/);
    assert.match(details, /What can be done\?/);
    assert.match(details, /Update review/);
    assert.match(details, /E2E Blocker/);
    assert.match(details, /E2E B/);
    assert.match(details, /Currently installed: 1\.0\.0 → selected: 2\.0\.0/);
    assert.match(details, /new version/);
    assert.match(details, /other installed mod/);
    await cdp.screenshot(join(scenario.artifactDir, 'B1-details.png'));
    await captureThemeScreenshots(cdp, scenario.artifactDir, 'B1-details');
    await pressEscape(cdp);
    await waitForFindingModalClosed(cdp);
    assert.equal(
      await cdp.evaluate(`!!document.querySelector('[data-testid="compat-override"]')`),
      true,
      'override stays available after closing the explanation',
    );
    const applyDisabled = await cdp.evaluate(
      `document.querySelector('[data-testid="update-review-apply"]')?.disabled`,
    );
    assert.equal(applyDisabled, true, 'update is blocked before override');
    await cdp.clickTestId('compat-override');
    await cdp.waitFor(
      `document.querySelector('[data-testid="update-review-apply"]')?.disabled === false`,
      10000,
      'override to enable update',
    );
    await cdp.clickTestId('update-review-apply');
    await cdp.waitFor(
      `!document.querySelector('[data-testid="update-review"]')`,
      60000,
      'review to close after override update',
    );
    await waitForJar(instance.modsDir, 'e2e-b-2.0.0.jar');
    assert.ok(!existsSync(join(instance.modsDir, 'e2e-b-1.0.0.jar')), 'old B removed');
    assert.ok(existsSync(join(instance.modsDir, 'e2e-blocker-1.0.0.jar')), 'blocker remains');
    const sidecar = readSidecar(instance.indexDir, 'e2e-b-2.0.0');
    assert.equal(sidecar.version_id, 'e2e_b_2');
    assertNoStaging(instance.modsDir);
  });
});

test('C: Update All sends one review for the whole dependency batch', { timeout: 120000 }, async () => {
  const scenario = await createScenario({ name: 'E2E C Batch', artifactName: 'C-batch' });
  const oldA = fabricJar(modDescriptor({ id: 'e2e_c_a', version: '1.0.0', name: 'E2E C A' }));
  const oldB = fabricJar(modDescriptor({ id: 'e2e_c_b', version: '1.0.0', name: 'E2E C B' }));
  const newA = fabricJar(modDescriptor({
    id: 'e2e_c_a', version: '2.0.0', name: 'E2E C A', depends: { e2e_c_b: '>=2.0' },
  }));
  const newB = fabricJar(modDescriptor({ id: 'e2e_c_b', version: '2.0.0', name: 'E2E C B' }));
  const fileA = scenario.provider.addFile('e2e-c-a-2.0.0.jar', newA);
  const fileB = scenario.provider.addFile('e2e-c-b-2.0.0.jar', newB);
  scenario.provider.setUpdate(sha1(oldA), scenario.provider.version({
    id: 'e2e_c_a_2', projectId: 'e2e_c_a', name: 'E2E C A', versionNumber: '2.0.0', file: fileA,
  }));
  scenario.provider.setUpdate(sha1(oldB), scenario.provider.version({
    id: 'e2e_c_b_2', projectId: 'e2e_c_b', name: 'E2E C B', versionNumber: '2.0.0', file: fileB,
  }));
  const instance = writeInstance(scenario.dataDir, {
    name: scenario.instanceName,
    mods: [
      {
        filename: 'e2e-c-a-1.0.0.jar', bytes: oldA, projectId: 'e2e_c_a',
        projectName: 'E2E C A', versionId: 'e2e_c_a_1', versionNumber: '1.0.0',
      },
      {
        filename: 'e2e-c-b-1.0.0.jar', bytes: oldB, projectId: 'e2e_c_b',
        projectName: 'E2E C B', versionId: 'e2e_c_b_1', versionNumber: '1.0.0',
      },
    ],
  });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickTestId('content-check-updates');
    await cdp.waitForTestId('update-row-e2e-c-a-1.0.0.jar', 30000);
    await cdp.waitForTestId('update-row-e2e-c-b-1.0.0.jar', 30000);
    await cdp.clickTestId('updates-apply-all');
    await cdp.waitForTestId('update-review', 30000);
    const reviewText = await cdp.text('[data-testid="update-review"]');
    assert.match(reviewText, /E2E C A/);
    assert.match(reviewText, /E2E C B/);
    assert.match(reviewText, /Updating selected mods/);
    const reviewCount = await cdp.evaluate(
      `document.querySelectorAll('[data-testid="update-review"]').length`,
    );
    assert.equal(reviewCount, 1, 'one review for the whole batch');
    await cdp.waitFor(
      `document.querySelector('[data-testid="compatibility-review"]')?.dataset.status === 'clear'`,
      60000,
      'clear batch review',
    );
    await cdp.clickTestId('update-review-apply');
    await cdp.waitFor(
      `!document.querySelector('[data-testid="update-review"]')`,
      60000,
      'batch review to close',
    );
    await waitForJar(instance.modsDir, 'e2e-c-a-2.0.0.jar');
    await waitForJar(instance.modsDir, 'e2e-c-b-2.0.0.jar');
    assert.ok(!existsSync(join(instance.modsDir, 'e2e-c-a-1.0.0.jar')));
    assert.ok(!existsSync(join(instance.modsDir, 'e2e-c-b-1.0.0.jar')));
    assert.equal(readSidecar(instance.indexDir, 'e2e-c-a-2.0.0').version_id, 'e2e_c_a_2');
    assert.equal(readSidecar(instance.indexDir, 'e2e-c-b-2.0.0').version_id, 'e2e_c_b_2');
    assertNoStaging(instance.modsDir);
  });
});

test('C2: Update All reports a partial batch and keeps the failed old mod', { timeout: 120000 }, async () => {
  const scenario = await createScenario({ name: 'E2E C Partial', artifactName: 'C2-partial' });
  const oldX = fabricJar(modDescriptor({ id: 'e2e_c2_x', version: '1.0.0', name: 'E2E C2 X' }));
  const oldY = fabricJar(modDescriptor({ id: 'e2e_c2_y', version: '1.0.0', name: 'E2E C2 Y' }));
  const newX = fabricJar(modDescriptor({ id: 'e2e_c2_x', version: '2.0.0', name: 'E2E C2 X' }));
  const newY = fabricJar(modDescriptor({ id: 'e2e_c2_y', version: '2.0.0', name: 'E2E C2 Y' }));
  const fileX = scenario.provider.addFile('e2e-c2-x-2.0.0.jar', newX);
  const fileY = scenario.provider.addFile('e2e-c2-y-2.0.0.jar', newY);
  scenario.provider.setUpdate(sha1(oldX), scenario.provider.version({
    id: 'e2e_c2_x_2', projectId: 'e2e_c2_x', name: 'E2E C2 X', versionNumber: '2.0.0', file: fileX,
  }));
  scenario.provider.setUpdate(sha1(oldY), scenario.provider.version({
    id: 'e2e_c2_y_2', projectId: 'e2e_c2_y', name: 'E2E C2 Y', versionNumber: '2.0.0',
    file: fileY, sha1Override: sha1(Buffer.from('bad partial checksum')),
  }));
  const instance = writeInstance(scenario.dataDir, {
    name: scenario.instanceName,
    mods: [
      {
        filename: 'e2e-c2-x-1.0.0.jar', bytes: oldX, projectId: 'e2e_c2_x',
        projectName: 'E2E C2 X', versionId: 'e2e_c2_x_1', versionNumber: '1.0.0',
      },
      {
        filename: 'e2e-c2-y-1.0.0.jar', bytes: oldY, projectId: 'e2e_c2_y',
        projectName: 'E2E C2 Y', versionId: 'e2e_c2_y_1', versionNumber: '1.0.0',
      },
    ],
  });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickTestId('content-check-updates');
    await cdp.waitForTestId('update-row-e2e-c2-x-1.0.0.jar', 30000);
    await cdp.waitForTestId('update-row-e2e-c2-y-1.0.0.jar', 30000);
    await cdp.clickTestId('updates-apply-all');
    await cdp.waitForTestId('update-review', 30000);
    await cdp.waitFor(
      `!!document.querySelector('[data-testid="compatibility-review"]') && document.querySelector('[data-testid="compatibility-review"]')?.dataset.status !== 'clear'`,
      60000,
      'partial batch review ready',
    );
    await cdp.clickTestId('update-review-apply');
    await cdp.waitFor(
      `!document.querySelector('[data-testid="update-review"]')`,
      60000,
      'partial batch review closes',
    );
    await waitForJar(instance.modsDir, 'e2e-c2-x-2.0.0.jar');
    assert.ok(!existsSync(join(instance.modsDir, 'e2e-c2-x-1.0.0.jar')), 'successful item replaced');
    assert.ok(existsSync(join(instance.modsDir, 'e2e-c2-y-1.0.0.jar')), 'failed item preserved');
    assert.ok(!existsSync(join(instance.modsDir, 'e2e-c2-y-2.0.0.jar')), 'failed item not published');
    assert.ok(
      !existsSync(join(instance.indexDir, 'e2e-c2-y-2.0.0.voidlauncher.json')),
      'failed item sidecar not published',
    );
    assert.equal(readSidecar(instance.indexDir, 'e2e-c2-x-2.0.0').version_id, 'e2e_c2_x_2');
    assert.equal(readSidecar(instance.indexDir, 'e2e-c2-y-1.0.0').version_id, 'e2e_c2_y_1');
    const body = await cdp.text('body');
    assert.match(body, /with errors/i);
    assertNoStaging(instance.modsDir);
  });
});

test('D: stale snapshot stops the batch and preserves the old mod', { timeout: 120000 }, async () => {
  const scenario = await createScenario({ name: 'E2E D Stale', artifactName: 'D-stale' });
  const oldBytes = fabricJar(modDescriptor({ id: 'e2e_d', version: '1.0.0', name: 'E2E D' }));
  const newBytes = fabricJar(modDescriptor({ id: 'e2e_d', version: '2.0.0', name: 'E2E D' }));
  const newFile = scenario.provider.addFile('e2e-d-2.0.0.jar', newBytes);
  scenario.provider.setUpdate(sha1(oldBytes), scenario.provider.version({
    id: 'e2e_d_2', projectId: 'e2e_d', name: 'E2E D', versionNumber: '2.0.0', file: newFile,
  }));
  const instance = writeInstance(scenario.dataDir, {
    name: scenario.instanceName,
    mods: [{
      filename: 'e2e-d-1.0.0.jar', bytes: oldBytes, projectId: 'e2e_d',
      projectName: 'E2E D', versionId: 'e2e_d_1', versionNumber: '1.0.0',
    }],
  });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickTestId('content-check-updates');
    await cdp.waitForTestId('update-row-e2e-d-1.0.0.jar', 30000);
    await cdp.clickTestId('update-apply-e2e-d-1.0.0.jar');
    await cdp.waitFor(
      `document.querySelector('[data-testid="compatibility-review"]')?.dataset.status === 'clear'`,
      60000,
      'clear review before external change',
    );
    writeFileSync(join(instance.modsDir, 'external-change.jar'), oldBytes);
    await cdp.clickTestId('update-review-apply');
    await cdp.waitFor(
      `!document.querySelector('[data-testid="update-review"]')`,
      30000,
      'review to close after stale snapshot',
    );
    await cdp.waitFor(
      `document.body.innerText.includes('Mod files changed during the update')`,
      10000,
      'stale snapshot error',
    );
    assert.ok(existsSync(join(instance.modsDir, 'e2e-d-1.0.0.jar')), 'old mod remains');
    assert.ok(existsSync(join(instance.modsDir, 'external-change.jar')), 'external file remains');
    assert.ok(!existsSync(join(instance.modsDir, 'e2e-d-2.0.0.jar')), 'new mod was not published');
    assert.equal(readSidecar(instance.indexDir, 'e2e-d-1.0.0').version_id, 'e2e_d_1');
    assert.ok(
      !existsSync(join(instance.indexDir, 'e2e-d-2.0.0.voidlauncher.json')),
      'new sidecar was not published',
    );
    assertNoStaging(instance.modsDir);
  });
});

test('E: six duplicate-ID groups aggregate into one explanation', { timeout: 120000 }, async () => {
  const scenario = await createScenario({ name: 'E2E E Duplicates', artifactName: 'E-duplicates' });
  const oldRoot = fabricJar(modDescriptor({ id: 'e2e_dup_root', version: '1.0.0', name: 'E2E Duplicate Root' }));
  const nested = Array.from({ length: 6 }, (_, index) => ({
    path: `META-INF/jars/dup-${index + 1}.jar`,
    descriptor: modDescriptor({ id: `dup_${index + 1}`, version: '1.0.0', name: `E2E Dup ${index + 1}` }),
  }));
  const newRoot = fabricJar(modDescriptor({
    id: 'e2e_dup_root', version: '2.0.0', name: 'E2E Duplicate Root',
    jars: nested.map((item) => item.path),
  }), nested);
  const newFile = scenario.provider.addFile('e2e-dup-root-2.0.0.jar', newRoot);
  scenario.provider.setUpdate(sha1(oldRoot), scenario.provider.version({
    id: 'e2e_dup_root_2', projectId: 'e2e_dup_root', name: 'E2E Duplicate Root',
    versionNumber: '2.0.0', file: newFile,
  }));
  const mods = [{
    filename: 'e2e-dup-root-1.0.0.jar', bytes: oldRoot, projectId: 'e2e_dup_root',
    projectName: 'E2E Duplicate Root', versionId: 'e2e_dup_root_1', versionNumber: '1.0.0',
  }, ...Array.from({ length: 6 }, (_, index) => {
    const n = index + 1;
    return {
      filename: `e2e-dup-${n}-1.0.0.jar`,
      bytes: fabricJar(modDescriptor({ id: `dup_${n}`, version: '1.0.0', name: `E2E Dup ${n}` })),
      projectId: `e2e_dup_${n}`,
      projectName: `E2E Dup ${n}`,
      versionId: `e2e_dup_${n}_1`,
      versionNumber: '1.0.0',
    };
  })];
  const instance = writeInstance(scenario.dataDir, { name: scenario.instanceName, mods });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickTestId('content-check-updates');
    await cdp.waitForTestId('update-row-e2e-dup-root-1.0.0.jar', 30000);
    await cdp.clickTestId('update-apply-e2e-dup-root-1.0.0.jar');
    await cdp.waitForTestId('duplicates', 60000);
    assert.equal(
      await cdp.evaluate(`document.querySelectorAll('[data-testid="duplicates"]').length`),
      1,
      'one duplicate-ID aggregate',
    );
    const reviewText = await cdp.text('[data-testid="duplicates"]');
    assert.match(reviewText, /\(6\)/);
    assert.match(reviewText, /E2E Duplicate Root/);
    assert.doesNotMatch(reviewText, /E2E Dup 4/);
    assert.equal(await cdp.evaluate(
      `document.querySelectorAll('[data-testid="compat-issue"][data-kind="duplicate"]').length`,
    ), 0);
    await cdp.screenshot(join(scenario.artifactDir, 'E1-review.png'));

    const details = await openFirstFindingDetails(cdp);
    assert.match(details, /Internal identifier matches \(6\)/);
    assert.match(details, /What was found\?/);
    assert.match(details, /Which mods are affected\?/);
    assert.match(details, /Why did this happen\?/);
    assert.match(details, /What can be done\?/);
    assert.match(details, /The selected or installed mods declare the same internal identifier/);
    assert.match(details, /This explanation combines 6 groups of matching identifiers/);
    assert.match(details, /new version/);
    assert.match(details, /other installed mod/);
    assert.match(details, /1\.0\.0/);
    assert.match(details, /2\.0\.0/);
    for (const name of ['E2E Duplicate Root', 'E2E Dup 1', 'E2E Dup 2', 'E2E Dup 3', 'E2E Dup 4', 'E2E Dup 5', 'E2E Dup 6']) {
      assert.equal((details.match(new RegExp(name, 'g')) ?? []).length, 1, `${name} once`);
    }
    assert.doesNotMatch(details, /dup_[1-6]/);
    await cdp.screenshot(join(scenario.artifactDir, 'E2-details.png'));

    await cdp.clickTestId('compatibility-finding-close');
    await waitForFindingModalClosed(cdp);
    assert.equal(await cdp.evaluate(`!!document.querySelector('[data-testid="compat-override"]')`), false);
    assert.equal(await cdp.evaluate(
      `document.querySelector('[data-testid="compatibility-review"]')?.dataset.status`,
    ), 'potential');
    await cdp.screenshot(join(scenario.artifactDir, 'E3-review-closed.png'));
    await cdp.clickTestId('update-review-cancel');
    await cdp.waitFor(`!document.querySelector('[data-testid="update-review"]')`, 10000, 'review closed');
  });
});

test('F: unknown missing dependency uses neutral wording and keeps policy', { timeout: 120000 }, async () => {
  const scenario = await createScenario({ name: 'E2E F Unknown', artifactName: 'F-unknown' });
  const oldBytes = fabricJar(modDescriptor({ id: 'e2e_f', version: '1.0.0', name: 'E2E F' }));
  const newBytes = fabricJar(modDescriptor({
    id: 'e2e_f', version: '2.0.0', name: 'E2E F',
    depends: { e2e_missing_component: '*' },
  }));
  const newFile = scenario.provider.addFile('e2e-f-2.0.0.jar', newBytes);
  scenario.provider.setUpdate(sha1(oldBytes), scenario.provider.version({
    id: 'e2e_f_2', projectId: 'e2e_f', name: 'E2E F', versionNumber: '2.0.0', file: newFile,
  }));
  writeInstance(scenario.dataDir, {
    name: scenario.instanceName,
    mods: [{
      filename: 'e2e-f-1.0.0.jar', bytes: oldBytes, projectId: 'e2e_f',
      projectName: 'E2E F', versionId: 'e2e_f_1', versionNumber: '1.0.0',
    }],
  });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickTestId('content-check-updates');
    await cdp.waitForTestId('update-row-e2e-f-1.0.0.jar', 30000);
    await cdp.clickTestId('update-apply-e2e-f-1.0.0.jar');
    await cdp.waitForTestId('update-review', 30000);
    await cdp.waitFor(
      `!!document.querySelector('[data-testid="compatibility-review"]') && document.querySelector('[data-testid="compatibility-review"]')?.dataset.status !== 'clear'`,
      60000,
      'non-clear dependency review',
    );
    const body = await cdp.text('[data-testid="update-review"]');
    assert.match(body, /Could not determine the required dependency/);
    assert.match(body, /Dependency information/);
    assert.doesNotMatch(body, /e2e_missing_component/);
    assert.doesNotMatch(body, /A required mod is missing/);
    assert.equal(await cdp.evaluate(`!!document.querySelector('[data-testid="compat-override"]')`), true);
    await cdp.clickTestId('update-review-cancel');
  });
});

test('G1: checksum failure leaves the old jar and reports an error', { timeout: 240000 }, async () => {
  const scenario = await createScenario({ name: 'E2E G Checksum', artifactName: 'G1-checksum' });
  const oldBytes = fabricJar(modDescriptor({ id: 'e2e_g1', version: '1.0.0', name: 'E2E G1' }));
  const newBytes = fabricJar(modDescriptor({ id: 'e2e_g1', version: '2.0.0', name: 'E2E G1' }));
  const newFile = scenario.provider.addFile('e2e-g1-2.0.0.jar', newBytes);
  scenario.provider.setUpdate(sha1(oldBytes), scenario.provider.version({
    id: 'e2e_g1_2', projectId: 'e2e_g1', name: 'E2E G1', versionNumber: '2.0.0',
    file: newFile, sha1Override: sha1(Buffer.from('wrong checksum')),
  }));
  const instance = writeInstance(scenario.dataDir, {
    name: scenario.instanceName,
    mods: [{
      filename: 'e2e-g1-1.0.0.jar', bytes: oldBytes, projectId: 'e2e_g1',
      projectName: 'E2E G1', versionId: 'e2e_g1_1', versionNumber: '1.0.0',
    }],
  });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickTestId('content-check-updates');
    await cdp.waitForTestId('update-row-e2e-g1-1.0.0.jar', 30000);
    await cdp.clickTestId('update-apply-e2e-g1-1.0.0.jar');
    await cdp.waitForTestId('update-review', 30000);
    await cdp.waitFor(
      `!!document.querySelector('[data-testid="compatibility-review"]') && document.querySelector('[data-testid="compatibility-review"]')?.dataset.status !== 'clear'`,
      60000,
      'incomplete review for bad checksum',
    );
    await cdp.clickTestId('update-review-apply');
    await cdp.waitFor(
      `!document.querySelector('[data-testid="update-review"]')`,
      60000,
      'review closes after failed download',
    );
    await cdp.waitFor(
      `document.body.innerText.includes('Failed to update E2E G1')`,
      15000,
      'update failure toast',
    );
    assert.ok(existsSync(join(instance.modsDir, 'e2e-g1-1.0.0.jar')), 'old jar remains');
    assert.ok(!existsSync(join(instance.modsDir, 'e2e-g1-2.0.0.jar')), 'bad jar not published');
    assert.ok(
      !existsSync(join(instance.indexDir, 'e2e-g1-2.0.0.voidlauncher.json')),
      'bad jar sidecar not published',
    );
    assert.equal(readSidecar(instance.indexDir, 'e2e-g1-1.0.0').version_id, 'e2e_g1_1');
    assertNoStaging(instance.modsDir);
  });
});

test('G2: sidecar publication failure rolls back the old jar and metadata', { timeout: 120000 }, async () => {
  const scenario = await createScenario({ name: 'E2E G Sidecar', artifactName: 'G2-sidecar' });
  const oldBytes = fabricJar(modDescriptor({ id: 'e2e_g2', version: '1.0.0', name: 'E2E G2' }));
  const newBytes = fabricJar(modDescriptor({ id: 'e2e_g2', version: '2.0.0', name: 'E2E G2' }));
  const newFile = scenario.provider.addFile('e2e-g2-2.0.0.jar', newBytes);
  scenario.provider.setUpdate(sha1(oldBytes), scenario.provider.version({
    id: 'e2e_g2_2', projectId: 'e2e_g2', name: 'E2E G2', versionNumber: '2.0.0', file: newFile,
  }));
  const instance = writeInstance(scenario.dataDir, {
    name: scenario.instanceName,
    mods: [{
      filename: 'e2e-g2-1.0.0.jar', bytes: oldBytes, projectId: 'e2e_g2',
      projectName: 'E2E G2', versionId: 'e2e_g2_1', versionNumber: '1.0.0',
    }],
  });
  const oldSidecar = readFileSync(join(instance.indexDir, 'e2e-g2-1.0.0.voidlauncher.json'), 'utf8');

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickTestId('content-check-updates');
    await cdp.waitForTestId('update-row-e2e-g2-1.0.0.jar', 30000);
    await cdp.clickTestId('update-apply-e2e-g2-1.0.0.jar');
    await cdp.waitFor(
      `document.querySelector('[data-testid="compatibility-review"]')?.dataset.status === 'clear'`,
      60000,
      'clear review before sidecar failure',
    );
    mkdirSync(join(instance.indexDir, 'e2e-g2-2.0.0.voidlauncher.json'));
    await cdp.clickTestId('update-review-apply');
    await cdp.waitFor(
      `!document.querySelector('[data-testid="update-review"]')`,
      60000,
      'review closes after sidecar failure',
    );
    await cdp.waitFor(
      `document.body.innerText.includes('Failed to update E2E G2')`,
      15000,
      'sidecar failure toast',
    );
    assert.ok(existsSync(join(instance.modsDir, 'e2e-g2-1.0.0.jar')), 'old jar restored');
    assert.equal(sha1(readFileSync(join(instance.modsDir, 'e2e-g2-1.0.0.jar'))), sha1(oldBytes));
    assert.ok(!existsSync(join(instance.modsDir, 'e2e-g2-2.0.0.jar')), 'new jar rolled back');
    assert.equal(
      readFileSync(join(instance.indexDir, 'e2e-g2-1.0.0.voidlauncher.json'), 'utf8'),
      oldSidecar,
      'old sidecar unchanged',
    );
    assertNoStaging(instance.modsDir);
  });
});

test('H: install review opens the shared explanation for a confirmed conflict', { timeout: 150000 }, async () => {
  const scenario = await createScenario({ name: 'E2E H Install', artifactName: 'H-install' });
  const blockerBytes = fabricJar(modDescriptor({
    id: 'e2e_h_blocker', version: '1.0.0', name: 'E2E H Blocker',
    breaks: { e2e_h_new: '*' },
  }));
  const candidateBytes = fabricJar(modDescriptor({
    id: 'e2e_h_new', version: '2.0.0', name: 'E2E H New',
  }));
  const candidateFile = scenario.provider.addFile('e2e-h-new-2.0.0.jar', candidateBytes);
  scenario.provider.version({
    id: 'e2e_h_new_2',
    projectId: 'e2e_h_new',
    name: 'E2E H New',
    versionNumber: '2.0.0',
    file: candidateFile,
  });
  writeInstance(scenario.dataDir, {
    name: scenario.instanceName,
    mods: [{
      filename: 'e2e-h-blocker-1.0.0.jar',
      bytes: blockerBytes,
      projectId: 'e2e_h_blocker',
      projectName: 'E2E H Blocker',
      versionId: 'e2e_h_blocker_1',
      versionNumber: '1.0.0',
    }],
  });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickByText('button', 'Download mods');
    await cdp.waitForSelector('input[aria-label="Search mods..."]', 15000);
    await setInputValue(cdp, 'input[aria-label="Search mods..."]', 'E2E H New');
    await cdp.clickByText('button', 'Find');
    await cdp.waitFor(
      `document.body.innerText.includes('E2E H New')`,
      20000,
      'install search result',
    );
    await cdp.clickByText('.content-list-row button', 'Add');
    await cdp.waitForSelector('.selection-bar', 10000);
    await cdp.waitFor(
      `document.querySelector('.selection-bar button:last-child')?.disabled === false`,
      15000,
      'install confirm to become available',
    );
    await cdp.clickByText('.selection-bar button', 'Confirm');
    await cdp.waitFor(
      `document.querySelector('[data-testid="compatibility-review"]')?.dataset.status === 'confirmed'`,
      60000,
      'confirmed install conflict',
    );
    const review = await cdp.text('[data-testid="compatibility-review"]');
    assert.match(review, /E2E H Blocker/);
    assert.match(review, /E2E H New/);
    assert.match(review, /Incompatibility found/);
    await cdp.screenshot(join(scenario.artifactDir, 'H1-review.png'));

    const details = await openFirstFindingDetails(cdp);
    assert.match(details, /Installation review/);
    assert.match(details, /What was found\?/);
    assert.match(details, /Which mods are affected\?/);
    assert.match(details, /Why did this happen\?/);
    assert.match(details, /What can be done\?/);
    assert.match(details, /E2E H Blocker/);
    assert.match(details, /E2E H New/);
    assert.match(details, /installed in the instance/);
    assert.match(details, /selected for installation/);
    assert.match(details, /1\.0\.0/);
    await cdp.screenshot(join(scenario.artifactDir, 'H2-details.png'));
    await captureThemeScreenshots(cdp, scenario.artifactDir, 'H2-details');

    // Focus trap: Tab from the dialog root moves to the close button and stays
    // inside the topmost dialog.
    const tabEvent = {
      key: 'Tab',
      code: 'Tab',
      windowsVirtualKeyCode: 9,
      nativeVirtualKeyCode: 9,
    };
    await cdp.send('Input.dispatchKeyEvent', { type: 'keyDown', ...tabEvent });
    await cdp.send('Input.dispatchKeyEvent', { type: 'keyUp', ...tabEvent });
    assert.equal(
      await cdp.evaluate(`(() => {
        const dialogs = [...document.querySelectorAll('[role="dialog"][aria-modal="true"]')];
        return dialogs[dialogs.length - 1]?.contains(document.activeElement) ?? false;
      })()`),
      true,
      'keyboard focus stays inside the details dialog',
    );

    await cdp.clickTestId('compatibility-finding-close');
    await waitForFindingModalClosed(cdp);
    assert.equal(
      await cdp.evaluate(`document.activeElement?.getAttribute('data-testid')`),
      'compat-details-open',
      'focus returns to the details button',
    );
    assert.equal(
      await cdp.evaluate(`!!document.querySelector('[data-testid="compat-override"]')`),
      true,
      'install override remains available',
    );
    assert.equal(
      await cdp.evaluate(
        `document.querySelector('[data-testid="compatibility-review"]')?.dataset.status`,
      ),
      'confirmed',
    );
    await cdp.screenshot(join(scenario.artifactDir, 'H3-review-closed.png'));
    await cdp.clickByText('.content-confirm button', 'Back');
    await cdp.waitFor(
      `!document.querySelector('[data-testid="compatibility-review"]')`,
      10000,
      'install review to close',
    );
  });
});

test('J (mock IPC bridge): Markdown images are inert until simulated backend hydration', { timeout: 120000 }, async () => {
  // The frontend calls the real `cmd_fetch_page_asset` command, but this
  // scenario installs e2e/lib/ipcBridge.mjs to answer it deterministically.
  // These assertions cover the renderer/hydration contract with simulated
  // backend results, not the real Rust SSRF/MIME/normalization code.
  const scenario = await createScenario({ name: 'E2E Inert Images', artifactName: 'J-inert-images' });
  const projectId = 'e2e_inert_images';
  const projectName = 'E2E Inert Images';
  const unique = `${Date.now()}_${Math.random().toString(36).slice(2, 8)}`;
  const controlledBase = `https://cdn.modrinth.com/__voidlauncher_e2e_inert_${unique}`;
  const pngBase64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';
  const jpegBase64 = '/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AKp//2Q==';
  const gifBase64 = 'R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==';
  const webpBase64 = 'UklGRiQAAABXRUJQVlA4IBgAAAAwAQCdASoBAAEAAwA0JaQAA3AA/vuUAAA=';
  const pngData = `data:image/png;base64,${pngBase64}`;
  const jpegData = `data:image/jpeg;base64,${jpegBase64}`;
  const gifData = `data:image/gif;base64,${gifBase64}`;
  const webpData = `data:image/webp;base64,${webpBase64}`;
  const inlineAvif = 'data:image/avif;base64,AAAA';

  const markdownParts = [];
  const responses = {};
  const remoteUrls = [];
  const expectedByAlt = new Map();
  const addRemote = (label, url, response, expectedState, expectedData = null) => {
    const normalized = new URL(url).href;
    assert.ok(!remoteUrls.includes(normalized), `unique test URL for ${label}`);
    remoteUrls.push(normalized);
    responses[normalized] = response;
    expectedByAlt.set(label, {
      url: normalized,
      state: expectedState,
      src: expectedState === 'loaded' ? expectedData : null,
    });
    markdownParts.push(`![${label}](${url})`);
  };

  const controlledCases = [
    ['png', pngData, 'loaded', pngData],
    ['jpeg', jpegData, 'loaded', jpegData],
    ['gif', gifData, 'loaded', gifData],
    ['webp', webpData, 'loaded', webpData],
    ['invalid-b64-length', 'data:image/png;base64,AAA', 'failed', null],
    ['invalid-b64-padding', 'data:image/png;base64,AB==', 'failed', null],
    ['svg', 'data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=', 'failed', null],
    ['xml', '<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"></svg>', 'failed', null],
    ['avif', 'data:image/avif;base64,AAAA', 'failed', null],
    ['empty-null', null, 'failed', null],
    ['empty-string', '', 'failed', null],
  ];
  for (const [label, value, expectedState, expectedData] of controlledCases) {
    addRemote(
      label,
      `${controlledBase}/${label}.png`,
      { kind: 'value', value },
      expectedState,
      expectedData,
    );
  }
  addRemote(
    'rejected-response',
    `${controlledBase}/rejected-response.png`,
    { kind: 'error', message: 'simulated backend rejection' },
    'failed',
  );

  const addressCases = [
    ['localhost', 'https://localhost'],
    ['loopback-v4', 'https://127.0.0.1'],
    ['loopback-v6', 'https://[::1]'],
    ['private-10', 'https://10.0.0.1'],
    ['private-192', 'https://192.168.1.1'],
    ['private-172', 'https://172.16.0.1'],
    ['link-local', 'https://169.254.169.254'],
    ['unresolvable', `https://unknown-${unique}.invalid`],
  ];
  for (const [label, origin] of addressCases) {
    addRemote(
      label,
      `${origin}/__voidlauncher_e2e_inert_${unique}/${label}.png`,
      { kind: 'error', message: 'simulated address-policy rejection' },
      'failed',
    );
  }

  markdownParts.push(`![inline-avif](${inlineAvif})`);
  markdownParts.push('[safe](https://example.com/docs)');
  markdownParts.push('[unsafe](data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=)');
  const markdownBody = markdownParts.join(' ');

  const bytes = fabricJar(modDescriptor({ id: projectId, version: '1.0.0', name: projectName }));
  const file = scenario.provider.addFile('e2e-inert-images-1.0.0.jar', bytes);
  scenario.provider.version({
    id: 'e2e_inert_images_1',
    projectId,
    name: projectName,
    versionNumber: '1.0.0',
    file,
  });
  scenario.provider.setProjectBody(projectId, markdownBody);
  writeInstance(scenario.dataDir, { name: scenario.instanceName, mods: [] });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await installIpcBridge(cdp, { responses, gateAssets: true });
    await cdp.waitFor(
      `document.body.innerText.includes(${JSON.stringify(scenario.instanceName)})`,
      30000,
      'instance card after bridge reload',
    );
    await cdp.waitFor(
      "document.getElementById('splash') === null",
      10000,
      'startup splash to clear after bridge reload',
    );

    const initialLocation = await cdp.evaluate('location.href');
    const controlUrl = `${controlledBase}/network-control.png`;
    await cdp.send('Network.enable');
    const requested = [];
    const stopNetwork = cdp.onEvent('Network.requestWillBeSent', (params) => {
      const url = typeof params?.request?.url === 'string' ? params.request.url : '';
      if (url) requested.push(url);
    });
    const pausedUrls = [];
    let controlFulfilled = false;
    await cdp.send('Fetch.enable', {
      patterns: [{ urlPattern: 'https://cdn.modrinth.com/*', requestStage: 'Request' }],
    });
    const stopFetch = cdp.onEvent('Fetch.requestPaused', (params) => {
      const url = typeof params?.request?.url === 'string' ? params.request.url : '';
      pausedUrls.push(url);
      if (url === controlUrl) {
        controlFulfilled = true;
        cdp.send('Fetch.fulfillRequest', {
          requestId: params.requestId,
          responseCode: 200,
          responseHeaders: [
            { name: 'Content-Type', value: 'image/png' },
            { name: 'Content-Length', value: String(Buffer.from(pngBase64, 'base64').length) },
          ],
          body: pngBase64,
        }).catch(() => {});
        return;
      }
      cdp.send('Fetch.failRequest', {
        requestId: params.requestId,
        errorReason: 'Failed',
      }).catch(() => {});
    });

    // Positive control: a CSP-allowed origin loaded through CDP Fetch
    // interception must produce Network.requestWillBeSent. This proves the
    // absence of the Markdown image URLs below is a real observation and not
    // a CSP-blocked request that never reached the network stack.
    const control = await cdp.evaluate(`new Promise((resolve) => {
      const img = document.createElement('img');
      img.id = '__vl_e2e_network_control';
      let settled = false;
      const timer = setTimeout(() => finish(false), 5000);
      function finish(loaded) {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        const width = img.naturalWidth;
        img.remove();
        resolve({ loaded, width });
      }
      img.onload = () => finish(true);
      img.onerror = () => finish(false);
      img.src = ${JSON.stringify(controlUrl)};
      document.body.appendChild(img);
    })`);
    assert.equal(control.loaded, true, 'CSP-allowed network control image must load through the test interceptor');
    assert.ok(control.width > 0, 'network control image must decode');
    await waitForCondition(
      () => requested.includes(controlUrl),
      5000,
      'Network.requestWillBeSent to observe the positive control',
    );
    assert.equal(controlFulfilled, true, 'Fetch interception must fulfill the positive control');
    assert.ok(pausedUrls.includes(controlUrl), 'Fetch.requestPaused must see the positive control');

    await openInstance(cdp, scenario.instanceName);
    await cdp.clickByText('button', 'Download mods');
    await cdp.waitForSelector('input[aria-label="Search mods..."]', 15000);
    await setInputValue(cdp, 'input[aria-label="Search mods..."]', projectName);
    await cdp.clickByText('button', 'Find');
    await cdp.waitFor(
      `document.body.innerText.includes(${JSON.stringify(projectName)})`,
      20000,
      'inert image project search result',
    );
    await cdp.waitForSelector('.content-list-row', 20000);
    await cdp.clickSelector('.content-list-row');
    await cdp.waitFor(
      `document.querySelectorAll('.md-content img').length >= ${remoteUrls.length + 1}`,
      20000,
      'inert Markdown images',
    );

    const snapshotImages = () => cdp.evaluate(`(() => Array.from(
      document.querySelectorAll('.md-content img'),
    ).map((img) => ({
      alt: img.getAttribute('alt'),
      src: img.getAttribute('src'),
      remote: img.getAttribute('data-vl-remote-src'),
      state: img.getAttribute('data-vl-state'),
    })))()`);

    await waitForCondition(async () => {
      const imgs = await snapshotImages();
      if (imgs.length !== remoteUrls.length + 1) return false;
      return imgs.every((img) => {
        if (img.alt === 'inline-avif') {
          return img.src === inlineAvif && img.remote === null && img.state === null;
        }
        const expected = expectedByAlt.get(img.alt);
        return !!expected
          && img.src === null
          && img.remote === expected.url
          && img.state === 'pending';
      });
    }, 20000, 'all Markdown images rendered inert and pending');

    const initial = await snapshotImages();
    const initialByAlt = new Map(initial.map((img) => [img.alt, img]));
    assert.equal(initial.length, remoteUrls.length + 1);
    assert.equal(initialByAlt.size, remoteUrls.length + 1, 'image alt labels are unique');
    for (const [alt, expected] of expectedByAlt) {
      const img = initialByAlt.get(alt);
      assert.ok(img, `image ${alt} present before hydration`);
      assert.equal(img.src, null, `${alt} must not expose an active src before hydration`);
      assert.equal(img.remote, expected.url, `${alt} carries only its inert backend URL`);
      assert.equal(img.state, 'pending', `${alt} waits for backend hydration`);
    }
    assert.equal(initialByAlt.get('inline-avif')?.src, inlineAvif, 'inline AVIF stays a local data URL');
    assert.equal(initialByAlt.get('inline-avif')?.remote, null);
    const initialBridge = await cdp.evaluate(`({
      assetCalls: window.__vlE2E.assetCalls,
      errors: window.__vlE2E.errors,
      pending: window.__vlE2E.pendingAssets.length,
    })`);
    assert.deepEqual(initialBridge.errors, []);
    assert.ok(initialBridge.assetCalls.length > 0, 'hydration requested backend assets');
    assert.ok(initialBridge.assetCalls.length <= 6, 'hydration obeys the concurrency limit');
    assert.ok(!initialBridge.assetCalls.includes(inlineAvif), 'inline AVIF is not sent to the backend');
    assert.equal(initialBridge.pending, initialBridge.assetCalls.length, 'all gated asset requests are pending');
    assert.equal(
      requested.some((url) => remoteUrls.includes(url)),
      false,
      'no remote URL is requested by the WebView before hydration settles',
    );
    assert.equal(
      pausedUrls.some((url) => url !== controlUrl),
      false,
      'no controlled image request besides the positive control was intercepted',
    );

    const released = await cdp.evaluate('window.__vlE2E.releaseAssets()');
    assert.ok(released > 0, 'gated backend responses were released');
    await waitForCondition(async () => {
      const imgs = await snapshotImages();
      if (imgs.length !== remoteUrls.length + 1) return false;
      const allSettled = imgs.every((img) => {
        if (img.alt === 'inline-avif') {
          return img.src === inlineAvif && img.remote === null && img.state === null;
        }
        return (img.state === 'loaded' || img.state === 'failed') && img.remote === null;
      });
      if (!allSettled) return false;
      const callCount = await cdp.evaluate('window.__vlE2E.assetCalls.length');
      return callCount === remoteUrls.length;
    }, 20000, 'all gated Markdown images to settle');

    const settled = await snapshotImages();
    const settledByAlt = new Map(settled.map((img) => [img.alt, img]));
    const finalBridge = await cdp.evaluate(`({
      assetCalls: window.__vlE2E.assetCalls,
      openerCalls: window.__vlE2E.openerCalls,
      errors: window.__vlE2E.errors,
      pending: window.__vlE2E.pendingAssets.length,
    })`);
    assert.deepEqual(finalBridge.errors, []);
    assert.equal(finalBridge.pending, 0);
    assert.equal(finalBridge.assetCalls.length, remoteUrls.length);
    assert.deepEqual(
      [...finalBridge.assetCalls].sort(),
      [...remoteUrls].sort(),
      'every remote image was resolved through the backend exactly once',
    );
    for (const [alt, expected] of expectedByAlt) {
      const img = settledByAlt.get(alt);
      assert.ok(img, `image ${alt} present after hydration`);
      assert.equal(img.remote, null, `${alt} must drop its inert URL after hydration`);
      if (expected.state === 'loaded') {
        assert.equal(img.state, 'loaded', `${alt} loaded`);
        assert.equal(img.src, expected.src, `${alt} uses the validated backend data URL`);
      } else {
        assert.equal(img.state, 'failed', `${alt} failed safely`);
        assert.equal(img.src, null, `${alt} must not fall back to the original URL`);
      }
    }
    for (const img of settled) {
      if (img.alt === 'inline-avif') {
        assert.equal(img.src, inlineAvif, 'inline AVIF remains unchanged');
        assert.equal(img.remote, null);
        continue;
      }
      assert.equal(img.remote, null);
      if (img.src !== null) {
        assert.match(
          img.src,
          /^data:image\/(?:png|jpeg|gif|webp);base64,/,
          `only PNG/JPEG/GIF/WebP backend data URLs may be installed after hydration: ${JSON.stringify(img)}`,
        );
      }
    }
    assert.equal(
      requested.some((url) => remoteUrls.includes(url)),
      false,
      'no original or forbidden remote URL was requested by the WebView',
    );
    assert.equal(
      pausedUrls.some((url) => url !== controlUrl),
      false,
      'no controlled-origin request besides the positive control reached interception',
    );
    assert.ok(requested.includes(controlUrl), 'the positive control request was observed');

    const links = await cdp.evaluate(`(() => {
      const anchors = [...document.querySelectorAll('.md-content a')];
      const unsafe = anchors.find((anchor) => anchor.textContent === 'unsafe');
      const safe = anchors.find((anchor) => anchor.textContent === 'safe');
      return {
        unsafeHref: unsafe?.getAttribute('href') ?? null,
        safeHref: safe?.getAttribute('href') ?? null,
        safeTarget: safe?.getAttribute('target') ?? null,
      };
    })()`);
    assert.equal(links.unsafeHref, null, 'data:image link href must be removed');
    assert.equal(links.safeHref, 'https://example.com/docs');
    assert.equal(links.safeTarget, null, 'target must not reach the WebView');

    const unsafeClick = await cdp.evaluate(`(() => {
      const anchor = [...document.querySelectorAll('.md-content a')]
        .find((item) => item.textContent === 'unsafe');
      if (!anchor) return null;
      const event = new MouseEvent('click', { bubbles: true, cancelable: true });
      anchor.dispatchEvent(event);
      return { defaultPrevented: event.defaultPrevented };
    })()`);
    assert.equal(unsafeClick?.defaultPrevented, true, 'unsafe Markdown link click is cancelled');
    await new Promise((resolve) => setTimeout(resolve, 150));
    assert.equal(await cdp.evaluate('location.href'), initialLocation, 'unsafe Markdown link cannot navigate the WebView');
    assert.deepEqual(await cdp.evaluate('window.__vlE2E.openerCalls'), []);

    const safeClick = await cdp.evaluate(`(() => {
      const anchor = [...document.querySelectorAll('.md-content a')]
        .find((item) => item.textContent === 'safe');
      if (!anchor) return null;
      const event = new MouseEvent('click', { bubbles: true, cancelable: true });
      anchor.dispatchEvent(event);
      return { defaultPrevented: event.defaultPrevented };
    })()`);
    assert.equal(safeClick?.defaultPrevented, true, 'safe Markdown link click is cancelled for the WebView');
    await waitForCondition(async () => {
      const calls = await cdp.evaluate('window.__vlE2E.openerCalls');
      return calls.includes('https://example.com/docs');
    }, 5000, 'safe Markdown link handed to the external opener');
    assert.equal(await cdp.evaluate('location.href'), initialLocation, 'safe Markdown link must not navigate the WebView');
    assert.deepEqual(
      await cdp.evaluate('window.__vlE2E.openerCalls'),
      ['https://example.com/docs'],
    );

    stopFetch();
    stopNetwork();
    await cdp.screenshot(join(scenario.artifactDir, 'J1-inert-image.png'));
  });
});

test('I: Markdown data-image links cannot navigate the WebView', { timeout: 120000 }, async () => {
  const scenario = await createScenario({ name: 'E2E Link Nav', artifactName: 'I-link-nav' });
  const projectId = 'e2e_link_nav';
  const projectName = 'E2E Link Nav';
  const bytes = fabricJar(modDescriptor({ id: projectId, version: '1.0.0', name: projectName }));
  const file = scenario.provider.addFile('e2e-link-nav-1.0.0.jar', bytes);
  scenario.provider.version({
    id: 'e2e_link_nav_1',
    projectId,
    name: projectName,
    versionNumber: '1.0.0',
    file,
  });
  scenario.provider.setProjectBody(
    projectId,
    '[unsafe](data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=) and [safe](https://example.com/docs)',
  );
  writeInstance(scenario.dataDir, { name: scenario.instanceName, mods: [] });

  await withApp(scenario, async (app) => {
    const { cdp } = app;
    await openInstance(cdp, scenario.instanceName);
    await cdp.clickByText('button', 'Download mods');
    await cdp.waitForSelector('input[aria-label="Search mods..."]', 15000);
    await setInputValue(cdp, 'input[aria-label="Search mods..."]', projectName);
    await cdp.clickByText('button', 'Find');
    await cdp.waitFor(
      `document.body.innerText.includes(${JSON.stringify(projectName)})`,
      20000,
      'markdown project search result',
    );
    await cdp.waitForSelector('.content-list-row', 20000);
    await cdp.clickSelector('.content-list-row');
    await cdp.waitFor(
      `!!document.querySelector('.md-content a')`,
      20000,
      'sanitized Markdown links',
    );

    const before = await cdp.evaluate('location.href');
    const links = await cdp.evaluate(`(() => {
      const anchors = [...document.querySelectorAll('.md-content a')];
      const unsafe = anchors.find((anchor) => anchor.textContent === 'unsafe');
      const safe = anchors.find((anchor) => anchor.textContent === 'safe');
      return {
        unsafeHref: unsafe?.getAttribute('href') ?? null,
        safeHref: safe?.getAttribute('href') ?? null,
        safeTarget: safe?.getAttribute('target') ?? null,
      };
    })()`);
    assert.equal(links.unsafeHref, null, 'data:image href must be removed');
    assert.equal(links.safeHref, 'https://example.com/docs');
    assert.equal(links.safeTarget, null, 'target must not reach the WebView');
    await cdp.screenshot(join(scenario.artifactDir, 'I1-markdown-links.png'));

    // Primary click: the handler must prevent navigation even though the
    // anchor is still present as inert text.
    await cdp.evaluate(`(() => {
      const anchor = [...document.querySelectorAll('.md-content a')]
        .find((item) => item.textContent === 'unsafe');
      anchor?.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
    })()`);
    await cdp.waitFor(
      `!!document.querySelector('.md-content')`,
      1000,
      'Markdown detail to remain after unsafe click',
    );
    assert.equal(await cdp.evaluate('location.href'), before);

    // Auxclick must take the same path.
    await cdp.evaluate(`(() => {
      const anchor = [...document.querySelectorAll('.md-content a')]
        .find((item) => item.textContent === 'unsafe');
      anchor?.dispatchEvent(new MouseEvent('auxclick', { bubbles: true, cancelable: true }));
    })()`);
    await cdp.waitFor(
      `!!document.querySelector('.md-content')`,
      1000,
      'Markdown detail to remain after unsafe auxclick',
    );
    assert.equal(await cdp.evaluate('location.href'), before);
    await cdp.screenshot(join(scenario.artifactDir, 'I2-after-unsafe-click.png'));
  });
});
