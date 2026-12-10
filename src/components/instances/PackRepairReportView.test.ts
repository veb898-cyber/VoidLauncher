// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, describe, expect, it } from 'vitest';
import { PackRepairReportView, type PackRepairReportData } from './PackRepairReportView';
import { useLanguageStore } from '../../stores/languageStore';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let container: HTMLDivElement | null = null;

afterEach(async () => {
  if (root) {
    await act(async () => {
      root?.unmount();
    });
  }
  container?.remove();
  root = null;
  container = null;
  useLanguageStore.setState({ language: 'en' });
});

async function render(
  report: PackRepairReportData,
  language: 'en' | 'ru' = 'en',
): Promise<string> {
  useLanguageStore.setState({ language });
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(createElement(PackRepairReportView, { report }));
  });
  return container.textContent ?? '';
}

const unavailableReport: PackRepairReportData = {
  checked: 2,
  restored: 1,
  skipped: 0,
  failed: [],
  unavailable: ['867964:8203766: SodiumTranslations.zip'],
};

describe('PackRepairReportView', () => {
  it('shows unavailable files as a partial result, never as full success', async () => {
    const text = await render(unavailableReport);
    expect(text).toContain('Restored 1 of 2 files');
    expect(text).toContain('Unavailable: 867964:8203766: SodiumTranslations.zip');
    expect(text).not.toBe('Restored 1 of 2 files');
  });

  it('renders the Russian labels', async () => {
    const text = await render(unavailableReport, 'ru');
    expect(text).toContain('Восстановлено 1 из 2 файлов');
    expect(text).toContain('Недоступны: 867964:8203766: SodiumTranslations.zip');
  });

  it('shows failed files separately from unavailable ones', async () => {
    const text = await render({
      checked: 3,
      restored: 1,
      skipped: 0,
      failed: ['network down'],
      unavailable: ['867964:8203766: SodiumTranslations.zip'],
    });
    expect(text).toContain('Failed: network down');
    expect(text).toContain('Unavailable: 867964:8203766');
  });

  it('shows full success only when nothing failed or is unavailable', async () => {
    const text = await render({
      checked: 2,
      restored: 2,
      skipped: 0,
      failed: [],
      unavailable: [],
    });
    expect(text).toBe('Restored 2 of 2 files');
  });
});
