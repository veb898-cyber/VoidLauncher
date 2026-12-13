import { describe, expect, it } from 'vitest';
import indexHtml from '../../index.html?raw';
import tauriConfigRaw from '../../src-tauri/tauri.conf.json?raw';
import mainSource from '../main.tsx?raw';
import appSource from '../App.tsx?raw';

const tauriConfig = JSON.parse(tauriConfigRaw) as {
  app: {
    windows: Array<{
      visible?: boolean;
      backgroundColor?: string;
      transparent?: boolean;
    }>;
  };
};

describe('startup splash wiring', () => {
  it('keeps the restrained theme-aware typographic splash', () => {
    expect(indexHtml).toContain('<h1 class="vl-splash__title">VOIDLAUNCHER</h1>');
    expect(indexHtml).toContain('color:var(--sp-text-from)');
    expect(indexHtml).toContain('background:var(--sp-a)');
    expect(indexHtml).toContain('#splash.is-waiting');
    expect(indexHtml).not.toContain('voidlauncher-logo.png');
    expect(indexHtml).not.toContain('M12 2L2 7l10 5 10-5-10-5z');
    expect(indexHtml).not.toContain('splash-spinner');
  });

  it('starts the native window hidden on a dark background', () => {
    const window = tauriConfig.app.windows[0];
    expect(window.visible).toBe(false);
    expect(window.transparent).toBe(false);
    expect(window.backgroundColor).toBeTruthy();
  });

  it('reveals the window from the frontend and ties splash removal to readiness', () => {
    expect(mainSource).toContain('cmd_show_main_window');
    expect(mainSource).toContain('requestAnimationFrame');
    expect(appSource).toContain('coordinateStartupSplash');
    expect(appSource).toContain('ensureInstallerLanguage');
    expect(appSource).toContain('Promise.allSettled');
  });

  it('has a last-resort failsafe when the bundle never mounts', () => {
    expect(indexHtml).toContain('__voidSplashFailsafe');
    expect(indexHtml).toContain('10000');
  });
});
