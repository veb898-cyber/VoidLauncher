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

test('E: six duplicate-ID groups aggregate into one disclosure', { timeout: 120000 }, async () => {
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
    await cdp.waitFor(
      `document.querySelector('[data-testid="duplicates"]')?.open === false`,
      5000,
      'duplicates collapsed',
    );
    const summaryText = await cdp.text('[data-testid="duplicates-summary"]');
    assert.match(summaryText, /\(6\)/);
    assert.equal(await cdp.evaluate(
      `document.querySelectorAll('[data-testid="compat-issue"][data-kind="duplicate"]').length`,
    ), 0);
    const groupCount = await cdp.evaluate(
      `document.querySelectorAll('[data-testid="duplicate-group"]').length`,
    );
    assert.equal(groupCount, 6);
    assert.equal(await cdp.visible('[data-testid="duplicate-group"]'), false);
    assert.equal(await cdp.visible('[data-testid="duplicates-technical"] .content-compatibility-review__duplicates-groups'), false);
    await cdp.screenshot(join(scenario.artifactDir, 'E1-collapsed.png'));

    await cdp.clickTestId('duplicates-summary');
    await cdp.waitFor(`document.querySelector('[data-testid="duplicates"]')?.open === true`, 5000, 'duplicates expanded');
    assert.equal(await cdp.visible('[data-testid="duplicates-mods"]'), true);
    assert.equal(await cdp.visible('[data-testid="duplicate-group"]'), false);
    const summaryNames = await cdp.evaluate(
      `(() => { const el = document.querySelector('[data-testid="duplicates-summary"] .content-compatibility-review__issue-mods'); return el ? getComputedStyle(el).display : null; })()`,
    );
    assert.equal(summaryNames, 'none', 'headline names hidden after expansion');
    const affectedText = await cdp.text('[data-testid="duplicates-mods"]');
    for (const name of ['E2E Duplicate Root', 'E2E Dup 1', 'E2E Dup 2', 'E2E Dup 3', 'E2E Dup 4', 'E2E Dup 5', 'E2E Dup 6']) {
      assert.equal((affectedText.match(new RegExp(name, 'g')) ?? []).length, 1, `${name} once`);
    }
    assert.equal(await cdp.visible('[data-testid="duplicates-technical"] .content-compatibility-review__duplicates-groups'), false);
    await cdp.screenshot(join(scenario.artifactDir, 'E2-collapsed-technical.png'));

    await cdp.clickSelector('[data-testid="duplicates-technical"] > summary');
    await cdp.waitFor(
      `document.querySelector('[data-testid="duplicates-technical"]')?.open === true`,
      5000,
      'technical details expanded',
    );
    assert.equal(await cdp.visible('[data-testid="duplicate-group"]'), true);
    const technicalText = await cdp.text('[data-testid="duplicates-technical"]');
    for (let n = 1; n <= 6; n += 1) {
      assert.match(technicalText, new RegExp(`E2E Dup ${n}`));
    }
    assert.match(technicalText, /selected/);
    assert.match(technicalText, /installed/);
    assert.match(technicalText, /1\.0\.0/);
    assert.doesNotMatch(technicalText, /dup_[1-6]/);
    await cdp.screenshot(join(scenario.artifactDir, 'E3-technical.png'));
    assert.equal(await cdp.evaluate(`!!document.querySelector('[data-testid="compat-override"]')`), false);
    assert.equal(await cdp.evaluate(
      `document.querySelector('[data-testid="compatibility-review"]')?.dataset.status`,
    ), 'potential');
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
