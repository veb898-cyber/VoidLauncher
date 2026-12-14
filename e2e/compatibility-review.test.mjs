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

test('J: Markdown images are inert until backend hydration', { timeout: 120000 }, async () => {
  const scenario = await createScenario({ name: 'E2E Inert Images', artifactName: 'J-inert-images' });
  const projectId = 'e2e_inert_images';
  const projectName = 'E2E Inert Images';
  const imageUrls = {
    allowed: `https://cdn.modrinth.com/__voidlauncher_e2e_inert_${Date.now()}.png`,
    private4: 'https://127.0.0.1/__voidlauncher_e2e_private4.png',
    private6: 'https://[::1]/__voidlauncher_e2e_private6.png',
    localhost: 'https://localhost/__voidlauncher_e2e_localhost.png',
    unknown: `https://unknown-${Date.now()}.invalid/__voidlauncher_e2e_unknown.png`,
  };
  const remoteUrls = Object.values(imageUrls);
  const imagesMarkdown = Object.entries(imageUrls)
    .map(([label, url]) => `![${label}](${url})`)
    .join(' ');
  const bytes = fabricJar(modDescriptor({ id: projectId, version: '1.0.0', name: projectName }));
  const file = scenario.provider.addFile('e2e-inert-images-1.0.0.jar', bytes);
  scenario.provider.version({
    id: 'e2e_inert_images_1',
    projectId,
    name: projectName,
    versionNumber: '1.0.0',
    file,
  });
  scenario.provider.setProjectBody(projectId, `before ${imagesMarkdown} after`);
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
      'inert image project search result',
    );

    const requested = [];
    await cdp.send('Network.enable');
    const stopListening = cdp.onEvent('Network.requestWillBeSent', (params) => {
      const url = params?.request?.url;
      if (url) requested.push(url);
    });

    await cdp.waitForSelector('.content-list-row', 20000);
    await cdp.clickSelector('.content-list-row');
    await cdp.waitFor(
      `document.querySelectorAll('.md-content img').length >= ${remoteUrls.length}`,
      20000,
      'inert Markdown images',
    );

    const snapshotImages = () => cdp.evaluate(`(() => Array.from(
      document.querySelectorAll('.md-content img'),
    ).map((img) => ({
      src: img.getAttribute('src'),
      remote: img.getAttribute('data-vl-remote-src'),
      state: img.getAttribute('data-vl-state'),
    })))()`);

    const initial = await snapshotImages();
    assert.equal(initial.length, remoteUrls.length);
    for (const image of initial) {
      assert.ok(
        image.src === null || image.src.startsWith('data:image/'),
        `the DOM must not expose a remote URL as an active src: ${JSON.stringify(image)}`,
      );
      assert.ok(
        image.remote === null || remoteUrls.includes(image.remote),
        `unexpected inert URL: ${JSON.stringify(image)}`,
      );
    }

    // The allowed origin is CSP-permitted and the private origins would be
    // reachable from the WebView, so an active original <img src> would show
    // up as a real Network request. Backend hydration is Rust-side and is not
    // visible to CDP.
    await new Promise((resolve) => setTimeout(resolve, 1500));
    const settled = await snapshotImages();
    for (const image of settled) {
      assert.ok(
        image.src === null || image.src.startsWith('data:image/'),
        `post-hydration src must be inert or a validated data URL: ${JSON.stringify(image)}`,
      );
    }
    for (const url of remoteUrls) {
      assert.equal(
        requested.some((requestedUrl) => requestedUrl === url),
        false,
        `the original remote URL must not be requested by the WebView: ${url}`,
      );
    }
    stopListening();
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
