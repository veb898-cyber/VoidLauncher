import { beforeEach, describe, expect, it, vi } from 'vitest';
import { t } from '../lib/i18n';
import type { ImportReport } from '../lib/importReport';

const { invoke, addToast } = vi.hoisted(() => ({
  invoke: vi.fn(),
  addToast: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('../components/ui/Toast', () => ({ addToast }));
vi.mock('./instanceStore', () => ({
  useInstanceStore: {
    getState: () => ({ instances: [], loadInstances: vi.fn(async () => {}) }),
  },
}));

import { useModpacksStore } from './modpacksStore';

function report(overrides: Partial<ImportReport> = {}): ImportReport & { instanceName: string } {
  return {
    total_files: 2,
    installed: 1,
    failed: [],
    skipped: 0,
    warnings: [],
    instanceName: 'Pack',
    ...overrides,
  };
}

describe('CurseForge failed-file retry while the integration is disabled', () => {
  beforeEach(() => {
    invoke.mockReset();
    addToast.mockReset();
    useModpacksStore.getState().resetInstall();
  });

  it('never calls the backend and shows the neutral message', async () => {
    const failed = {
      file_name: 'a.jar',
      project_id: 11,
      file_id: 22,
      reason: 'download failed',
      retryable: true,
    };
    useModpacksStore.setState({ installReport: report({ failed: [failed] }) });

    await useModpacksStore.getState().retryFailedInstallFiles();

    expect(invoke).not.toHaveBeenCalled();
    expect(addToast).toHaveBeenCalledWith(t('modpacks.curseforge_unavailable'), 'info');
  });

  it('keeps the failed-file report intact for a later retry after access is restored', async () => {
    const failed = {
      file_name: 'a.jar',
      project_id: 11,
      file_id: 22,
      reason: 'download failed',
      retryable: true,
    };
    useModpacksStore.setState({ installReport: report({ failed: [failed] }) });

    await useModpacksStore.getState().retryFailedInstallFiles();

    expect(useModpacksStore.getState().installReport).not.toBeNull();
    expect(useModpacksStore.getState().installReport!.failed).toEqual([failed]);
    expect(useModpacksStore.getState().retryingInstallFiles).toBe(false);
  });

  it('does not start a retry when there is no failure report', async () => {
    useModpacksStore.setState({ installReport: null });

    await useModpacksStore.getState().retryFailedInstallFiles();

    expect(invoke).not.toHaveBeenCalled();
    expect(addToast).not.toHaveBeenCalled();
  });
});
