// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProviderProject, ProviderSearchPage } from '../../lib/contentProviders';
// Import the large browser module once during collection rather than inside the
// first test: its transform/render must not compete with the rest of the
// parallel test suite inside the per-test timeout.
import { ContentBrowser } from './ContentBrowser';

const providerMocks = vi.hoisted(() => ({
  search: vi.fn(),
  popular: vi.fn(),
  getProject: vi.fn(),
  getVersions: vi.fn(),
  openUrl: vi.fn(async () => {}),
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async () => null),
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async () => () => {}),
}));
vi.mock('@tauri-apps/plugin-opener', () => ({
  openUrl: providerMocks.openUrl,
}));
vi.mock('../../lib/contentProviders', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../lib/contentProviders')>();
  return {
    ...actual,
    getProvider: () => ({
      id: 'modrinth' as const,
      search: providerMocks.search,
      popular: providerMocks.popular,
      getProject: providerMocks.getProject,
      getVersions: providerMocks.getVersions,
    }),
  };
});

class FakeIntersectionObserver {
  static instances: FakeIntersectionObserver[] = [];
  private readonly callback: IntersectionObserverCallback;

  constructor(callback: IntersectionObserverCallback, _options?: IntersectionObserverInit) {
    this.callback = callback;
    FakeIntersectionObserver.instances.push(this);
  }

  observe() {}
  disconnect() {}
  unobserve() {}
  takeRecords(): IntersectionObserverEntry[] {
    return [];
  }

  trigger(isIntersecting: boolean) {
    this.callback(
      [{ isIntersecting } as IntersectionObserverEntry],
      this as unknown as IntersectionObserver,
    );
  }
}

function project(id: number): ProviderProject {
  return {
    project_id: `p${id}`,
    title: `Project ${id}`,
    description: `Description ${id}`,
    icon_url: null,
    project_type: 'mod',
    downloads: 1000 - id,
    slug: `project-${id}`,
    date_published: '2026-01-01T00:00:00Z',
  };
}

function page(start: number, count: number, total: number): ProviderSearchPage {
  return {
    hits: Array.from({ length: count }, (_, index) => project(start + index)),
    offset: start,
    limit: 50,
    total_hits: total,
  };
}

async function flush() {
  await Promise.resolve();
  await Promise.resolve();
}

describe('ContentBrowser pagination', () => {
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    localStorage.clear();
    FakeIntersectionObserver.instances = [];
    (globalThis as unknown as { IntersectionObserver: unknown }).IntersectionObserver =
      FakeIntersectionObserver;
    window.matchMedia = vi.fn().mockReturnValue({
      matches: false,
      media: '',
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    });
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    };
    providerMocks.search.mockReset();
    providerMocks.popular.mockReset();
    providerMocks.getProject.mockReset();
    providerMocks.getVersions.mockReset();
    providerMocks.openUrl.mockClear();

    container = document.createElement('div');
    document.body.appendChild(container);
    root = createRoot(container);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    container.remove();
  });

  async function renderBrowser() {
    await act(async () => {
      root.render(
        createElement(ContentBrowser, {
          instanceName: 'Test',
          contentType: 'mod',
          mcVersion: '1.21.1',
          loader: 'fabric',
          onClose: () => {},
          onInstalled: () => {},
          installedProjectIds: new Set<string>(),
        }),
      );
      await flush();
    });
  }

  function rows(): number {
    return container.querySelectorAll('.content-list-row').length;
  }

  async function scrollToSentinel() {
    const observers = FakeIntersectionObserver.instances;
    const observer = observers[observers.length - 1];
    expect(observer).toBeDefined();
    await act(async () => {
      observer?.trigger(true);
      await flush();
    });
  }

  it('keeps loading pages after the sentinel stays visible (120 results)', async () => {
    providerMocks.popular.mockImplementation(async ({ offset }: { offset: number }) => {
      if (offset === 0) return page(0, 50, 120);
      if (offset === 50) return page(50, 50, 120);
      if (offset === 100) return page(100, 20, 120);
      return page(offset, 0, 120);
    });

    await renderBrowser();
    expect(rows()).toBe(50);
    expect(providerMocks.popular).toHaveBeenCalledTimes(1);

    const observersAfterFirstPage = FakeIntersectionObserver.instances.length;
    await scrollToSentinel();

    expect(rows()).toBe(100);
    const popularCalls = providerMocks.popular.mock.calls;
    expect(popularCalls[popularCalls.length - 1]?.[0].offset).toBe(50);
    // A fast response may never commit a loadingMore=true render. The
    // sentinel must be re-observed when the item list changes regardless.
    expect(FakeIntersectionObserver.instances.length).toBeGreaterThan(
      observersAfterFirstPage,
    );

    await scrollToSentinel();
    expect(rows()).toBe(120);
    const callsAfterSecondPage = providerMocks.popular.mock.calls;
    expect(callsAfterSecondPage[callsAfterSecondPage.length - 1]?.[0].offset).toBe(100);

    await scrollToSentinel();
    expect(rows()).toBe(120);
    expect(providerMocks.popular).toHaveBeenCalledTimes(3);
  });

  it('shows a retry action and continues after a page request fails', async () => {
    let failOnce = true;
    providerMocks.popular.mockImplementation(async ({ offset }: { offset: number }) => {
      if (offset === 0) return page(0, 50, 100);
      if (failOnce) {
        failOnce = false;
        throw new Error('network down');
      }
      return page(50, 50, 100);
    });

    await renderBrowser();
    await scrollToSentinel();

    expect(rows()).toBe(50);
    const alert = container.querySelector('[role="alert"]');
    expect(alert?.textContent).toContain('network down');

    const retry = Array.from(container.querySelectorAll('button'))
      .find((button) => button.textContent === 'Retry');
    expect(retry).toBeDefined();
    await act(async () => {
      retry?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      await flush();
    });

    expect(rows()).toBe(100);
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(providerMocks.popular.mock.calls.map((call) => call[0].offset)).toEqual([
      0,
      50,
      50,
    ]);
  });

  it('never navigates the WebView from Markdown and opens only HTTP(S) externally', async () => {
    providerMocks.popular.mockResolvedValue(page(0, 1, 1));
    providerMocks.getProject.mockResolvedValue({
      project_id: 'p0',
      title: 'Project 0',
      description: 'Description 0',
      body: '[unsafe](data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=) and [safe](https://example.com/docs)',
    });
    providerMocks.getVersions.mockResolvedValue([]);

    await renderBrowser();
    const row = container.querySelector('.content-list-row');
    expect(row).not.toBeNull();
    await act(async () => {
      row?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      await flush();
    });

    const md = container.querySelector('.md-content');
    expect(md).not.toBeNull();
    const anchors = Array.from(md?.querySelectorAll('a') ?? []);
    const unsafe = anchors.find((anchor) => anchor.textContent === 'unsafe');
    const safe = anchors.find((anchor) => anchor.textContent === 'safe');
    expect(unsafe).toBeDefined();
    expect(safe).toBeDefined();
    expect(unsafe?.getAttribute('href')).toBeNull();
    expect(safe?.getAttribute('href')).toBe('https://example.com/docs');

    const unsafeClick = new MouseEvent('click', { bubbles: true, cancelable: true });
    unsafe?.dispatchEvent(unsafeClick);
    expect(unsafeClick.defaultPrevented).toBe(true);
    expect(providerMocks.openUrl).not.toHaveBeenCalled();

    const safeClick = new MouseEvent('click', { bubbles: true, cancelable: true });
    safe?.dispatchEvent(safeClick);
    expect(safeClick.defaultPrevented).toBe(true);
    expect(providerMocks.openUrl).toHaveBeenCalledWith('https://example.com/docs');

    providerMocks.openUrl.mockClear();
    const auxClick = new MouseEvent('auxclick', { bubbles: true, cancelable: true });
    unsafe?.dispatchEvent(auxClick);
    expect(auxClick.defaultPrevented).toBe(true);
    expect(providerMocks.openUrl).not.toHaveBeenCalled();
  });
});
