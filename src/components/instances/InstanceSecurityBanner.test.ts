// @vitest-environment jsdom
import { createElement } from 'react';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { InstanceSecurityBanner } from './InstanceSecurityBanner';
import { useLanguageStore } from '../../stores/languageStore';
import type { FreeTypeReport } from '../../lib/freeTypeSecurity';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-opener', () => ({ openUrl: vi.fn() }));

const invokeMock = vi.mocked(invoke);

function report(overrides: Partial<FreeTypeReport> = {}): FreeTypeReport {
  return {
    status: 'no_known_advisory',
    freetype_version: '2.13.0',
    lwjgl_version: '3.3.2',
    library_name: 'org.lwjgl:lwjgl-freetype:3.3.2',
    integrity: 'verified',
    integrity_detail: null,
    advisories: [],
    recommendation: 'none',
    mapping_source: 'lwjgl-release-notes',
    source_url: null,
    reason: null,
    ...overrides,
  };
}

const vulnerable = report({
  status: 'vulnerable',
  advisories: [{
    id: 'CVE-2025-27363',
    affected_versions: '2.13.0 and earlier',
    fixed_version: '2.13.1',
    url: 'https://nvd.nist.gov/vuln/detail/CVE-2025-27363',
  }],
});

async function render(instanceName = 'QA') {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root = createRoot(container);
  await act(async () => {
    root.render(createElement(InstanceSecurityBanner, { instanceName }));
  });
  return { container, root };
}

describe('FreeType security notice', () => {
  beforeEach(() => {
    useLanguageStore.setState({ language: 'ru' });
    invokeMock.mockReset();
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  });

  it('shows only the compact warning for a confirmed vulnerability', async () => {
    invokeMock.mockResolvedValue(vulnerable);
    const { container, root } = await render();
    expect(container.textContent).toContain('Обнаружена проблема безопасности');
    expect(container.textContent).not.toContain('CVE-2025-27363');
    expect(container.textContent).not.toContain('LWJGL');
    root.unmount();
    container.remove();
  });

  it('expands localized technical details on demand', async () => {
    invokeMock.mockResolvedValue(vulnerable);
    const { container, root } = await render();
    const toggle = container.querySelector('button[aria-expanded]') as HTMLButtonElement;
    expect(toggle).toBeTruthy();
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    await act(async () => {
      toggle.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    expect(container.textContent).toContain('CVE-2025-27363');
    expect(container.textContent).toContain('Затронутые версии:');
    expect(container.textContent).toContain('2.13.0 и ниже');
    expect(container.textContent).not.toContain('and earlier');
    expect(container.textContent).toContain('2.13.1');
    expect(container.textContent).toContain('Официальный бюллетень');
    root.unmount();
    container.remove();
  });

  it.each(['unknown', 'no_known_advisory'] as const)(
    'does not show an unlisted/unknown %s state in the instance view',
    async (status) => {
      invokeMock.mockResolvedValue(report({ status }));
      const { container, root } = await render();
      expect(container.textContent).toBe('');
      root.unmount();
      container.remove();
    },
  );

  it('uses theme variables instead of fixed colors, so both themes inherit it', async () => {
    invokeMock.mockResolvedValue(vulnerable);
    const { container, root } = await render();
    expect(container.innerHTML).toContain('var(--color-warning)');
    expect(container.innerHTML).toContain('var(--text-primary)');
    root.unmount();
    container.remove();
  });

  it('surfaces a real integrity mismatch without inventing a CVE', async () => {
    invokeMock.mockResolvedValue(report({ integrity: 'mismatch' }));
    const { container, root } = await render();
    expect(container.textContent).toContain('Не пройдена проверка целостности библиотеки');
    expect(container.textContent).not.toContain('CVE-');
    root.unmount();
    container.remove();
  });
});
