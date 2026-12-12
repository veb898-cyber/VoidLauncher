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
    freetype_version: '2.13.2',
    lwjgl_version: '3.3.3',
    library_name: 'org.lwjgl:lwjgl-freetype:3.3.3',
    integrity: 'verified',
    integrity_detail: null,
    advisories: [],
    recommendation: 'none',
    mapping_source: 'lwjgl_release_notes',
    source_url: 'https://github.com/LWJGL/lwjgl3/releases/tag/3.3.3',
    reason: null,
    ...overrides,
  };
}

const vulnerable = report({
  status: 'vulnerable',
  advisories: [{
    id: 'CVE-2026-23865',
    library: 'FreeType',
    affected_versions: '2.13.2–2.13.3 and 2.14.0–2.14.1',
    fixed_version: '2.14.2',
    severity: 'medium',
    confidence: 'confirmed',
    sources: [
      'https://github.com/advisories/GHSA-878v-mxg6-vj8f',
      'https://nvd.nist.gov/vuln/detail/CVE-2026-23865',
    ],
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

async function openHelp(container: HTMLElement) {
  const help = container.querySelector('.instance-security-notice__help') as HTMLButtonElement;
  expect(help).toBeTruthy();
  await act(async () => {
    help.dispatchEvent(new MouseEvent('click', { bubbles: true }));
  });
  return document.querySelector('[role="dialog"]') as HTMLElement;
}

function closeByEscape() {
  act(() => {
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
  });
}

describe('FreeType security notice', () => {
  beforeEach(() => {
    useLanguageStore.setState({ language: 'ru' });
    invokeMock.mockReset();
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    document.body.innerHTML = '';
  });

  it('shows only a compact warning, never the advisory details inline', async () => {
    invokeMock.mockResolvedValue(vulnerable);
    const { container, root } = await render();
    expect(container.textContent).toContain('Обнаружена известная уязвимость библиотеки шрифтов');
    expect(container.textContent).not.toContain('CVE-2026-23865');
    expect(container.textContent).not.toContain('LWJGL');
    expect(container.textContent).not.toContain('Подробнее');
    expect(container.querySelector('.instance-security-notice__help')).toBeTruthy();
    expect(container.querySelector('[aria-expanded]')).toBeNull();
    root.unmount();
    container.remove();
  });

  it('opens the localized explanation modal and closes it with Escape', async () => {
    invokeMock.mockResolvedValue(vulnerable);
    const { container, root } = await render();
    const dialog = await openHelp(container);

    expect(dialog).toBeTruthy();
    expect(dialog.textContent).toContain('FreeType — библиотека обработки шрифтов');
    expect(dialog.textContent).toContain('CVE-2026-23865');
    expect(dialog.textContent).toContain('2.14.2');
    expect(dialog.textContent).toContain(
      'Для эксплуатации этой уязвимости программе необходимо обработать специально подготовленный шрифт',
    );
    expect(dialog.textContent).toContain('не удалённое выполнение кода');
    expect(dialog.textContent).toContain('GitHub Advisory');
    expect(dialog.textContent).toContain('NVD');
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(document.activeElement).toBe(dialog);

    closeByEscape();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    root.unmount();
    container.remove();
  });

  it('closes the modal with the footer button', async () => {
    invokeMock.mockResolvedValue(vulnerable);
    const { container, root } = await render();
    const dialog = await openHelp(container);
    const close = [...dialog.querySelectorAll('button')]
      .find((button) => button.textContent?.trim() === 'Закрыть') as HTMLButtonElement;
    expect(close).toBeTruthy();
    await act(async () => {
      close.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    root.unmount();
    container.remove();
  });

  it('renders the same explanation in English', async () => {
    useLanguageStore.setState({ language: 'en' });
    invokeMock.mockResolvedValue(vulnerable);
    const { container, root } = await render();
    expect(container.textContent).toContain('A known font library vulnerability was found');
    const dialog = await openHelp(container);
    expect(dialog.textContent).toContain('FreeType is the font-processing library');
    expect(dialog.textContent).toContain(
      'For this vulnerability to be exploited, the program must process a specially crafted font',
    );
    expect(dialog.textContent).toContain('Potential impact');
    expect(dialog.textContent).toContain('When the risk applies');
    root.unmount();
    container.remove();
  });

  it.each(['unknown', 'no_known_advisory', 'not_used'] as const)(
    'does not show an unlisted/unknown %s state in the instance view',
    async (status) => {
      invokeMock.mockResolvedValue(report({ status }));
      const { container, root } = await render();
      expect(container.textContent).toBe('');
      root.unmount();
      container.remove();
    },
  );

  it('does not surface an unreadable hash as a vulnerability warning', async () => {
    invokeMock.mockResolvedValue(report({ status: 'no_known_advisory', integrity: 'error' }));
    const { container, root } = await render();
    expect(container.textContent).toBe('');
    root.unmount();
    container.remove();
  });

  it('keeps integrity and vulnerability as separate notices', async () => {
    invokeMock.mockResolvedValue(report({
      integrity: 'mismatch',
      integrity_detail: 'native JAR does not match the publisher SHA-1',
    }));
    const { container, root } = await render();
    expect(container.textContent).toContain('Не пройдена проверка целостности библиотеки шрифтов');
    expect(container.textContent).not.toContain('CVE-');
    const dialog = await openHelp(container);
    expect(dialog.textContent).toContain('Что проверено?');
    expect(dialog.textContent).toContain('SHA-1');
    expect(dialog.textContent).not.toContain('CVE-');
    expect(dialog.textContent).toContain('native JAR does not match');
    root.unmount();
    container.remove();
  });

  it('uses the shared theme classes for normal themes and Liquid Glass', async () => {
    invokeMock.mockResolvedValue(vulnerable);
    const { container, root } = await render();
    expect(container.querySelector('.instance-security-notice')).toBeTruthy();
    expect(container.querySelector('.instance-security-notice__help')).toBeTruthy();
    root.unmount();
    container.remove();
    expect(
      (document.body.innerHTML.includes('instance-security-notice')),
    ).toBe(false);
  });
});
