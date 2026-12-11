import test from 'node:test';
import assert from 'node:assert/strict';
import { writeInstance } from './lib/fixtures.mjs';
import { createScenario } from './lib/scenario.mjs';
import { launchApp } from './lib/app.mjs';

// Installed before the reload so it runs before the application's own scripts.
// It records whether the splash was present from the first document, when the
// leaving transition started, and when the element was finally removed.
const SPLASH_PROBE = `(() => {
  const probe = {
    startedAt: performance.now(),
    initial: false,
    leavingAt: null,
    removedAt: null,
    done: false,
    theme: null,
    splashBg: null,
    splashAccent: null,
    splashStart: null,
    reducedMotion: null,
  };
  window.__splashProbe = probe;
  let timer = 0;
  const tick = () => {
    if (probe.done) return;
    const splash = document.getElementById('splash');
    if (splash) {
      probe.initial = true;
      if (probe.splashStart === null) {
        probe.splashStart = typeof window.__voidSplashStart === 'number'
          ? window.__voidSplashStart
          : performance.now();
      }
      if (probe.theme === null) {
        const root = document.documentElement;
        const style = getComputedStyle(root);
        probe.theme = root.getAttribute('data-theme') || 'standard';
        probe.splashBg = style.getPropertyValue('--sp-bg').trim();
        probe.splashAccent = style.getPropertyValue('--sp-a').trim();
        probe.reducedMotion = root.dataset.reduceEffects === 'on'
          || (typeof matchMedia === 'function'
            && matchMedia('(prefers-reduced-motion: reduce)').matches);
      }
      if (probe.leavingAt === null && splash.classList.contains('is-leaving')) {
        probe.leavingAt = performance.now();
      }
      return;
    }
    if (probe.initial) {
      probe.removedAt = performance.now();
      probe.done = true;
      clearInterval(timer);
    }
  };
  timer = setInterval(tick, 10);
  document.addEventListener('DOMContentLoaded', tick);
  window.addEventListener('load', tick);
})();`;

test('startup splash covers first paint and leaves only after readiness', { timeout: 120000 }, async () => {
  const scenario = await createScenario({
    name: 'E2E Startup Splash',
    artifactName: 'startup-splash',
  });
  writeInstance(scenario.dataDir, {
    name: scenario.instanceName,
    mods: [],
  });

  let app;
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

    await app.cdp.send('Page.enable');
    await app.cdp.send('Page.addScriptToEvaluateOnNewDocument', {
      source: SPLASH_PROBE,
    });

    async function reloadWithAppearance(theme, liquidGlass) {
      await app.cdp.evaluate(`(() => {
        localStorage.setItem('voidlauncher-theme', ${JSON.stringify(theme)});
        localStorage.setItem('voidlauncher-liquid-glass', ${JSON.stringify(liquidGlass ? '1' : '0')});
        return true;
      })()`);
      await app.cdp.send('Page.reload', { ignoreCache: true });
      await app.cdp.waitFor(
        'window.__splashProbe && window.__splashProbe.done',
        15000,
        'startup splash lifecycle',
      );
      const probe = await app.cdp.evaluate('window.__splashProbe');
      assert.equal(probe.initial, true, 'the splash must exist from the first document');
      const timing = JSON.stringify({
        startedAt: probe.startedAt,
        splashStart: probe.splashStart,
        leavingAt: probe.leavingAt,
        removedAt: probe.removedAt,
        reducedMotion: probe.reducedMotion,
      });
      const minimumIntro = probe.reducedMotion ? 70 : 500;
      assert.notEqual(probe.leavingAt, null, `the splash never entered its exit transition (${timing})`);
      assert.ok(
        probe.leavingAt - probe.splashStart >= minimumIntro,
        `the splash intro was too short (${probe.leavingAt - probe.splashStart}ms; ${timing})`,
      );
      assert.ok(
        probe.removedAt >= probe.leavingAt,
        `the splash was removed before its exit transition (${timing})`,
      );
      assert.ok(
        probe.removedAt - probe.splashStart < 9000,
        `the splash did not clear in time (${probe.removedAt - probe.splashStart}ms; ${timing})`,
      );
      assert.equal(
        await app.cdp.evaluate("document.getElementById('splash') === null"),
        true,
        'the splash must not stay on top of the loaded UI',
      );
      assert.ok(
        await app.cdp.evaluate('document.body.innerText.length > 0'),
        'the main UI must be mounted after the splash leaves',
      );
      return probe;
    }

    const ember = await reloadWithAppearance('ember', false);
    assert.equal(ember.theme, 'ember');
    assert.equal(String(ember.splashBg).toLowerCase(), '#121110');
    assert.equal(String(ember.splashAccent).toLowerCase(), '#dca568');

    const liquidGlass = await reloadWithAppearance('ember', true);
    assert.equal(liquidGlass.theme, 'lg');
    assert.match(String(liquidGlass.splashBg), /hsl\(228/i);
    assert.match(String(liquidGlass.splashAccent), /hsl\(214/i);
  } finally {
    await app?.stop().catch(() => {});
    await scenario.cleanup();
  }
});
