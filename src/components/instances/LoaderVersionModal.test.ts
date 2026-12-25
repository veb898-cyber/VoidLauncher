// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { useLanguageStore } from '../../stores/languageStore';
import { LoaderVersionModal } from './LoaderVersionModal';

const { invokeMock, listenMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(async () => () => {}),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ listen: listenMock }));

let container: HTMLDivElement;
let root: Root;

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) =>
    window.setTimeout(() => callback(Date.now()), 0),
  );
  vi.stubGlobal('cancelAnimationFrame', (handle: number) => window.clearTimeout(handle));
});

beforeEach(() => {
  useLanguageStore.setState({ language: 'en' });
  invokeMock.mockReset();
  listenMock.mockReset();
  listenMock.mockResolvedValue(() => {});
  invokeMock.mockImplementation(async (command: string) => {
    if (command === 'cmd_get_fabric_versions') {
      return { versions: [{ version: '0.16.0', stable: true }], total: 1 };
    }
    if (command === 'cmd_update_instance_loader') return null;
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
  });
}

function buttonByText(text: string): HTMLButtonElement | undefined {
  return Array.from(document.querySelectorAll('button')).find(
    (button) => button.textContent?.trim() === text,
  );
}

describe('LoaderVersionModal lifecycle', () => {
  it('cancels the delayed onUpdated callback when the dialog closes first', async () => {
    vi.useFakeTimers();
    const onUpdated = vi.fn();
    const onClose = vi.fn();
    const render = (open: boolean) => {
      root.render(
        createElement(LoaderVersionModal, {
          open,
          instanceName: 'Pack',
          loader: 'Fabric',
          mcVersion: '1.21.1',
          currentVersion: '0.15.0',
          onClose,
          onUpdated,
        }),
      );
    };

    await act(async () => render(true));
    await flush();
    const version = document.querySelector<HTMLButtonElement>('.loader-version-item');
    expect(version).not.toBeNull();
    await act(async () => {
      version?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      await flush();
    });
    const install = buttonByText('Install 0.16.0');
    expect(install).toBeDefined();
    await act(async () => {
      install?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      await flush();
    });

    expect(invokeMock).toHaveBeenCalledWith('cmd_update_instance_loader', expect.objectContaining({
      instanceName: 'Pack',
      loaderVersion: '0.16.0',
    }));
    await act(async () => {
      vi.advanceTimersByTime(1199);
    });
    expect(onUpdated).not.toHaveBeenCalled();

    // Closing before the 1.2s hand-off must invalidate the timer; a toast or
    // another dialog opened later must not be overwritten by this stale event.
    await act(async () => render(false));
    await act(async () => {
      vi.advanceTimersByTime(5000);
    });
    expect(onUpdated).not.toHaveBeenCalled();
  });

  it('still reports the new version once when the dialog stays open', async () => {
    vi.useFakeTimers();
    const onUpdated = vi.fn();
    const render = (open: boolean) => {
      root.render(
        createElement(LoaderVersionModal, {
          open,
          instanceName: 'Pack',
          loader: 'Fabric',
          mcVersion: '1.21.1',
          currentVersion: '0.15.0',
          onClose: () => {},
          onUpdated,
        }),
      );
    };

    await act(async () => render(true));
    await flush();
    await act(async () => {
      document
        .querySelector<HTMLButtonElement>('.loader-version-item')
        ?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      await flush();
      buttonByText('Install 0.16.0')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      await flush();
    });
    await act(async () => {
      vi.advanceTimersByTime(1200);
    });
    expect(onUpdated).toHaveBeenCalledTimes(1);
    expect(onUpdated).toHaveBeenCalledWith('0.16.0');
  });
});
