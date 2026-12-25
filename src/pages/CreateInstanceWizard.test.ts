// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi, type Mock } from 'vitest';
import { useInstanceStore } from '../stores/instanceStore';
import { useLanguageStore } from '../stores/languageStore';
import { CreateInstanceWizard } from './CreateInstanceWizard';

const { invokeMock, listenMock, openDialogMock, toastMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(async () => () => {}),
  openDialogMock: vi.fn(),
  toastMock: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ listen: listenMock }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: openDialogMock }));
vi.mock('../components/ui/Toast', () => ({ addToast: toastMock }));

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (error: unknown) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

let container: HTMLDivElement;
let root: Root;
let createMock: Mock<
  (name: string, mcVersion: string, loader?: string, loaderVersion?: string) => Promise<void>
>;
let installMock: Mock<(versionUrl: string, instanceId?: string) => Promise<string>>;
let loadInstancesMock: Mock<() => Promise<void>>;

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) =>
    window.setTimeout(() => callback(Date.now()), 0),
  );
  vi.stubGlobal('cancelAnimationFrame', (handle: number) => window.clearTimeout(handle));
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }));
});

beforeEach(() => {
  useLanguageStore.setState({ language: 'en' });
  createMock = vi.fn<(name: string, mcVersion: string, loader?: string, loaderVersion?: string) => Promise<void>>(async () => {});
  installMock = vi.fn<(versionUrl: string, instanceId?: string) => Promise<string>>(async () => 'ok');
  loadInstancesMock = vi.fn<() => Promise<void>>(async () => {});
  useInstanceStore.setState({
    instances: [],
    createInstance: createMock,
    installVersion: installMock,
    loadInstances: loadInstancesMock,
  });
  invokeMock.mockReset();
  listenMock.mockReset();
  listenMock.mockResolvedValue(() => {});
  openDialogMock.mockReset();
  toastMock.mockReset();
  invokeMock.mockImplementation(async (command: string) => {
    if (command === 'cmd_get_versions') {
      return {
        versions: [
          { id: '1.21.1', type: 'release', url: 'https://example.invalid/1.21.1.json' },
        ],
      };
    }
    if (command === 'cmd_log_toast') return null;
    return null;
  });
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.useRealTimers();
});

async function flush(): Promise<void> {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
}

function buttonByText(text: string): HTMLButtonElement | undefined {
  return Array.from(document.querySelectorAll('button')).find(
    (button) => button.textContent?.trim() === text,
  );
}

function footerButton(text: string): HTMLButtonElement | undefined {
  return Array.from(document.querySelectorAll('.modal__footer button')).find(
    (button) => button.textContent?.trim() === text,
  ) as HTMLButtonElement | undefined;
}

function modeTab(text: string): HTMLButtonElement | undefined {
  return Array.from(document.querySelectorAll('.create-wizard__mode button')).find(
    (button) => button.textContent?.trim() === text,
  ) as HTMLButtonElement | undefined;
}

async function setInputValue(input: HTMLInputElement | null, value: string) {
  expect(input).not.toBeNull();
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set;
  await act(async () => {
    setter?.call(input, value);
    input?.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

function renderWizard(open: boolean, onClose: (() => void) | null = null) {
  root.render(
    createElement(CreateInstanceWizard, {
      open,
      onClose: onClose ?? (() => {}),
    }),
  );
}

describe('CreateInstanceWizard operation lifecycle', () => {
  it('drops loader pages that arrive after the wizard was closed and reopened', async () => {
    const firstLoaderPage = deferred<unknown>();
    const secondLoaderPage = deferred<unknown>();
    let loaderRequest = 0;
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'cmd_get_versions') {
        return { versions: [{ id: '1.21.1', type: 'release', url: 'https://example.invalid/v.json' }] };
      }
      if (command === 'cmd_get_fabric_versions') {
        loaderRequest += 1;
        return loaderRequest === 1 ? firstLoaderPage.promise : secondLoaderPage.promise;
      }
      return null;
    });

    await act(async () => renderWizard(true));
    await flush();
    await act(async () => {
      buttonByText('Fabric')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    await flush();
    expect(loaderRequest).toBe(1);

    await act(async () => renderWizard(false));
    await act(async () => renderWizard(true));
    await flush();
    await act(async () => {
      buttonByText('Fabric')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    await flush();
    expect(loaderRequest).toBe(2);

    await act(async () => {
      firstLoaderPage.resolve({ versions: [{ version: 'stale-0.1', stable: true }], total: 1 });
    });
    await flush();
    expect(document.body.textContent).not.toContain('stale-0.1');

    await act(async () => {
      secondLoaderPage.resolve({ versions: [{ version: 'fresh-0.2', stable: true }], total: 1 });
    });
    await flush();
    expect(document.body.textContent).toContain('fresh-0.2');
  });

  it('ignores a file chosen after the wizard was closed and reopened', async () => {
    const dialogPending = deferred<string | null>();
    openDialogMock.mockImplementation(() => dialogPending.promise);

    await act(async () => renderWizard(true));
    await flush();
    await act(async () => {
      modeTab('Import')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    await flush();
    await act(async () => {
      buttonByText('Select Modpack File')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    await flush();
    expect(openDialogMock).toHaveBeenCalledTimes(1);

    await act(async () => renderWizard(false));
    await act(async () => renderWizard(true));
    await flush();
    await act(async () => dialogPending.resolve('C:\\packs\\stale.mrpack'));
    await flush();

    expect(
      invokeMock.mock.calls.some(([command]) => command === 'cmd_probe_modpack'),
    ).toBe(false);
    expect(document.body.textContent).not.toContain('stale.mrpack');
  });

  it('blocks dismissal and duplicate creation while a create is running', async () => {
    const createPending = deferred<void>();
    const installPending = deferred<string>();
    createMock.mockImplementation(() => createPending.promise);
    installMock.mockImplementation(() => installPending.promise);
    const onClose = vi.fn();

    await act(async () => renderWizard(true, onClose));
    await flush();
    await setInputValue(
      document.querySelector<HTMLInputElement>('#wizard-name'),
      'Pack',
    );
    const createButton = footerButton('Create Instance');
    expect(createButton).toBeDefined();
    expect(createButton?.disabled).toBe(false);
    await act(async () => {
      createButton?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    await flush();
    expect(createMock).toHaveBeenCalledTimes(1);

    // The operation owns the dialog: Escape, overlay click and Cancel must not
    // close it or let the form start a second overlapping create.
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      document
        .querySelector('.modal-overlay')
        ?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    expect(onClose).not.toHaveBeenCalled();
    expect(document.querySelector('.modal-overlay')).not.toBeNull();
    expect(footerButton('Cancel')?.disabled).toBe(true);
    expect(document.querySelector<HTMLInputElement>('#wizard-name')?.disabled).toBe(true);
    const busyButton = footerButton('Create Instance');
    await act(async () => {
      busyButton?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    expect(createMock).toHaveBeenCalledTimes(1);

    await act(async () => createPending.resolve());
    await flush();
    expect(installMock).toHaveBeenCalledTimes(1);
    await act(async () => installPending.resolve('ok'));
    await flush();
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('abandons an old create continuation after a reopen', async () => {
    const createPending = deferred<void>();
    createMock.mockImplementation(() => createPending.promise);
    const onClose = vi.fn();

    await act(async () => renderWizard(true, onClose));
    await flush();
    await setInputValue(
      document.querySelector<HTMLInputElement>('#wizard-name'),
      'Pack',
    );
    await act(async () => {
      footerButton('Create Instance')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    await flush();
    expect(createMock).toHaveBeenCalledTimes(1);

    await act(async () => renderWizard(false, onClose));
    await act(async () => renderWizard(true, onClose));
    await flush();
    await act(async () => createPending.resolve());
    await flush();

    expect(installMock).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(document.querySelector<HTMLInputElement>('#wizard-name')?.value).toBe('');
  });

  it('prevents duplicate retry calls and keeps the wizard busy during retry', async () => {
    const retryPending = deferred<unknown>();
    openDialogMock.mockResolvedValue('C:\\packs\\pack.mrpack');
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'cmd_get_versions') return { versions: [] };
      if (command === 'cmd_probe_modpack') {
        return {
          format: 'CurseForge',
          name: 'Pack',
          mc_version: '1.21.1',
          loader: 'Fabric',
          loader_version: '0.16.0',
          summary: null,
        };
      }
      if (command === 'cmd_import_modpack') {
        return {
          instance: { name: 'Pack' },
          report: {
            total_files: 2,
            installed: 1,
            failed: [
              {
                file_name: 'a.jar',
                project_id: 10,
                file_id: 100,
                reason: 'network',
                retryable: true,
              },
            ],
            skipped: 0,
            warnings: [],
          },
        };
      }
      if (command === 'cmd_retry_curseforge_import_files') return retryPending.promise;
      return null;
    });
    const onClose = vi.fn();

    await act(async () => renderWizard(true, onClose));
    await flush();
    await act(async () => {
      modeTab('Import')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    await flush();
    await act(async () => {
      buttonByText('Select Modpack File')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    await flush();
    expect(document.querySelector<HTMLInputElement>('#wizard-name')?.value).toBe('Pack');
    await act(async () => {
      footerButton('Import')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    await flush();
    expect(buttonByText('Retry download (1)')).toBeDefined();

    const retry = buttonByText('Retry download (1)');
    await act(async () => {
      retry?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      retry?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    await flush();
    expect(
      invokeMock.mock.calls.filter(([command]) => command === 'cmd_retry_curseforge_import_files'),
    ).toHaveLength(1);
    expect(footerButton('Cancel')?.disabled).toBe(true);
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    });
    expect(onClose).not.toHaveBeenCalled();

    await act(async () => {
      retryPending.resolve({
        total_files: 1,
        installed: 1,
        failed: [],
        skipped: 0,
        warnings: [],
      });
    });
    await flush();
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
