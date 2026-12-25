// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { useLanguageStore } from '../../stores/languageStore';
import { useSettingsStore } from '../../stores/settingsStore';
import { InstanceEditor } from './InstanceEditor';

const { invokeMock, listenMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(async () => () => {}),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ listen: listenMock }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn(async () => null) }));
vi.mock('../ui/Toast', () => ({ addToast: vi.fn() }));

let container: HTMLDivElement;
let root: Root;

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
  useSettingsStore.setState({
    config: {
      data_dir: 'C:\\data',
      client_id: 'client',
      default_memory_mb: 4096,
      max_memory_mb: 8192,
      default_gc_preset: 'g1gc',
      default_jvm_args: [],
      java_path: null,
      after_launch_action: 'minimize',
      proxy_enabled: false,
      proxy_addr: '',
      proxy_port: 0,
      use_system_proxy: false,
      proxy_only: true,
      show_snapshots: false,
      show_old_versions: false,
      curseforge_api_key: '',
      elyby_skins_in_game: true,
      rooms_enabled: false,
      check_mod_compatibility_on_install: true,
      check_mod_compatibility_on_update: true,
      auto_update_java: true,
      freetype_vulnerability_notifications: true,
    },
  });
  invokeMock.mockReset();
  listenMock.mockReset();
  listenMock.mockResolvedValue(() => {});
  invokeMock.mockImplementation(async (command: string) => {
    if (command === 'cmd_detect_system_ram') return 16384;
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

describe('InstanceEditor loader update', () => {
  it('keeps unsaved edits and the editor open after a loader update', async () => {
    vi.useFakeTimers();
    const onClose = vi.fn();
    const onSaved = vi.fn();
    const instance = {
      name: 'Pack',
      mc_version: '1.21.1',
      loader: 'Fabric',
      loader_version: '0.15.0',
      notes: '',
    };

    await act(async () => {
      root.render(
        createElement(InstanceEditor, {
          open: true,
          instance,
          onClose,
          onSaved,
        }),
      );
      await flush();
    });

    const notes = document.querySelector<HTMLInputElement>('#edit-notes');
    expect(notes).not.toBeNull();
    const setValue = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set;
    await act(async () => {
      setValue?.call(notes, 'unsaved local notes');
      notes?.dispatchEvent(new Event('input', { bubbles: true }));
    });
    expect(notes?.value).toBe('unsaved local notes');

    const changeVersion = buttonByText('Change version\u2026');
    expect(changeVersion).toBeDefined();
    await act(async () => {
      changeVersion?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      await flush();
    });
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
      await flush();
    });

    expect(onSaved).toHaveBeenCalledWith('Pack');
    expect(onClose).not.toHaveBeenCalled();
    expect(document.querySelector<HTMLInputElement>('#edit-notes')?.value).toBe('unsaved local notes');
    expect(document.querySelector('[role="dialog"][aria-label="Edit Instance"]')).not.toBeNull();
  });
});
