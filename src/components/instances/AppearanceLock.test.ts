// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useInstanceStore, type Instance } from '../../stores/instanceStore';
import { useLanguageStore } from '../../stores/languageStore';
import { useEventStore } from '../../hooks/useGameEvents';

const { fixtureInstances } = vi.hoisted(() => {
  const make = (name: string) => ({
    id: `id-${name}`,
    name,
    mc_version: '1.21.1',
    loader: 'Vanilla',
    loader_version: null,
    loader_profile: null,
    memory_mb: null,
    jvm_args: null,
    java_path: null,
    resolution: null,
    icon: null,
    banner: null,
    created_at: '2026-01-01T00:00:00Z',
    last_played: null,
    play_time_seconds: 0,
    notes: '',
  });
  return { fixtureInstances: [make('Alpha'), make('Beta')] };
});

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async (command: string) => {
    if (command === 'cmd_list_instances') return fixtureInstances;
    if (command === 'cmd_list_accounts') return [];
    return null;
  }),
}));

// The appearance controls live in the shell; avoid launching unrelated tab
// screens (file watchers / network effects) just to inspect the header.
vi.mock('./ContentManager', () => ({ ContentManager: () => null }));
vi.mock('./WorldsManager', () => ({ WorldsManager: () => null }));
vi.mock('./ServersManager', () => ({ ServersManager: () => null }));
vi.mock('./ScreenshotsGallery', () => ({ ScreenshotsGallery: () => null }));
vi.mock('./InstanceSecurityBanner', () => ({ InstanceSecurityBanner: () => null }));
vi.mock('./InstanceEditor', () => ({ InstanceEditor: () => null }));

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
  true;

if (typeof globalThis.ResizeObserver === 'undefined') {
  class ResizeObserverStub {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  }
  Object.defineProperty(globalThis, 'ResizeObserver', {
    writable: true,
    value: ResizeObserverStub,
  });
}
if (typeof globalThis.requestAnimationFrame !== 'function') {
  Object.defineProperty(globalThis, 'requestAnimationFrame', {
    writable: true,
    value: (callback: FrameRequestCallback) => setTimeout(() => callback(0), 0),
  });
  Object.defineProperty(globalThis, 'cancelAnimationFrame', {
    writable: true,
    value: (id: number) => clearTimeout(id),
  });
}
if (typeof window.matchMedia !== 'function') {
  Object.defineProperty(window, 'matchMedia', {
    writable: true,
    value: () => ({
      matches: false,
      media: '',
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    }),
  });
}

const roots: Root[] = [];
const containers: HTMLElement[] = [];

async function mount(element: ReturnType<typeof createElement>): Promise<HTMLElement> {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root = createRoot(container);
  roots.push(root);
  containers.push(container);
  await act(async () => {
    root.render(element);
    await Promise.resolve();
  });
  return container;
}

async function renderHome(): Promise<HTMLElement> {
  const { Home } = await import('../../pages/Home');
  return mount(createElement(Home, { onNavigate: () => {} }));
}

async function renderDetail(): Promise<HTMLElement> {
  const { InstanceDetail } = await import('./InstanceDetail');
  return mount(createElement(InstanceDetail, { onNavigate: () => {} }));
}

function homeIconButton(container: HTMLElement, name: string): HTMLButtonElement {
  const cards = Array.from(container.querySelectorAll<HTMLElement>('.instance-card'));
  const card = cards.find(
    (el) => el.querySelector('.instance-card__name')?.textContent === name,
  );
  expect(card).toBeTruthy();
  const button = card!.querySelector<HTMLButtonElement>('.instance-card__icon');
  expect(button).toBeTruthy();
  return button!;
}

function detailAppearanceButton(container: HTMLElement): HTMLButtonElement {
  const button = Array.from(container.querySelectorAll<HTMLButtonElement>('button')).find(
    (el) => el.getAttribute('aria-label')?.startsWith('Change instance appearance') ?? false,
  );
  expect(button).toBeTruthy();
  return button!;
}

describe('instance appearance controls while a game is running', () => {
  beforeEach(() => {
    useLanguageStore.setState({ language: 'en' });
    useInstanceStore.setState({
      instances: fixtureInstances as Instance[],
      selectedInstance: 'Alpha',
      isLoading: false,
      error: null,
      isLaunching: false,
      launchStatus: null,
      elybySkinsPrompt: null,
    });
    useEventStore.setState({ runningGameIds: [], runningGamePids: {} });
  });

  afterEach(async () => {
    await act(async () => {
      for (const root of roots.splice(0)) root.unmount();
    });
    for (const container of containers.splice(0)) container.remove();
  });

  it('disables the Home icon control for the running instance only and states why', async () => {
    useEventStore.setState({ runningGameIds: ['Alpha'], runningGamePids: {} });
    const container = await renderHome();
    const alpha = homeIconButton(container, 'Alpha');
    expect(alpha.disabled).toBe(true);
    expect(alpha.getAttribute('aria-disabled')).toBe('true');
    expect(alpha.getAttribute('aria-label')).toContain(
      'Appearance cannot be changed while this instance is running. Close the game first.',
    );
    const beta = homeIconButton(container, 'Beta');
    expect(beta.disabled).toBe(false);
    expect(beta.getAttribute('aria-label')).toBe('Change Icon');
  });

  it('keeps the Home icon control enabled when no game is running', async () => {
    const container = await renderHome();
    expect(homeIconButton(container, 'Alpha').disabled).toBe(false);
    expect(homeIconButton(container, 'Beta').disabled).toBe(false);
  });

  it('disables the InstanceDetail appearance control for the running instance and states why', async () => {
    useEventStore.setState({ runningGameIds: ['Alpha'], runningGamePids: {} });
    const container = await renderDetail();
    const trigger = detailAppearanceButton(container);
    expect(trigger.disabled).toBe(true);
    expect(trigger.getAttribute('aria-disabled')).toBe('true');
    expect(trigger.getAttribute('aria-label')).toBe(
      'Change instance appearance: Appearance cannot be changed while this instance is running. Close the game first.',
    );

    // Switching to a non-running instance unlocks the control (and the
    // already-mounted control re-enables when the game exits).
    await act(async () => {
      useInstanceStore.setState({ selectedInstance: 'Beta' });
    });
    const otherTrigger = detailAppearanceButton(container);
    expect(otherTrigger.disabled).toBe(false);
    expect(otherTrigger.getAttribute('aria-label')).toBe('Change instance appearance');

    await act(async () => {
      useInstanceStore.setState({ selectedInstance: 'Alpha' });
    });
    expect(detailAppearanceButton(container).disabled).toBe(true);
    await act(async () => {
      useEventStore.setState({ runningGameIds: [], runningGamePids: {} });
    });
    expect(detailAppearanceButton(container).disabled).toBe(false);
  });

  it('shows the locked explanation and disables open menu actions if a game starts', async () => {
    useEventStore.setState({ runningGameIds: ['Alpha'], runningGamePids: {} });
    const container = await renderDetail();
    // The trigger is disabled, and the mounted menu/picker lock is driven by
    // the same per-instance running state; opening is rejected while running.
    const trigger = detailAppearanceButton(container);
    await act(async () => {
      trigger.click();
    });
    expect(container.querySelector('[role="menu"]')).toBeNull();

    await act(async () => {
      useEventStore.setState({ runningGameIds: [], runningGamePids: {} });
    });
    const enabled = detailAppearanceButton(container);
    expect(enabled.disabled).toBe(false);
    await act(async () => {
      enabled.click();
    });
    expect(container.querySelector('[role="menu"]')).not.toBeNull();
    await act(async () => {
      useEventStore.setState({ runningGameIds: ['Alpha'], runningGamePids: {} });
    });
    const menu = container.querySelector<HTMLElement>('[role="menu"]');
    expect(menu).not.toBeNull();
    expect(menu!.textContent).toContain(
      'Appearance cannot be changed while this instance is running. Close the game first.',
    );
    for (const item of Array.from(menu!.querySelectorAll<HTMLButtonElement>('button'))) {
      expect(item.disabled).toBe(true);
    }
  });

  it('provides the locked explanation in both languages', async () => {
    const { t } = await import('../../lib/i18n');
    const { en } = await import('../../lib/i18n/en');
    const { ru } = await import('../../lib/i18n/ru');
    useLanguageStore.setState({ language: 'ru' });
    expect(t('instances.appearance_locked_running')).toBe(
      ru['instances.appearance_locked_running'],
    );
    expect(ru['instances.appearance_locked_running']).toMatch(/[\u0400-\u04FF]/);
    useLanguageStore.setState({ language: 'en' });
    expect(t('instances.appearance_locked_running')).toBe(
      en['instances.appearance_locked_running'],
    );
    expect(t('instances.appearance_locked_running')).toContain('Close the game first');
  });
});
