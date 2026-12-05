// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  usePagedCatalog,
  type CatalogPage,
  type CatalogPageRequest,
  type PagedCatalog,
} from './usePagedCatalog';

interface Item {
  project_id: string;
  title: string;
}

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

function item(id: number): Item {
  return { project_id: `p${id}`, title: `Project ${id}` };
}

function page(start: number, count: number, total: number): CatalogPage<Item> {
  return {
    hits: Array.from({ length: count }, (_, index) => item(start + index)),
    total_hits: total,
  };
}

const request = (overrides: Partial<CatalogPageRequest> = {}): CatalogPageRequest => ({
  mode: 'popular',
  query: '',
  projectType: 'mod',
  mcVersion: '1.21.1',
  loader: 'fabric',
  index: 'downloads',
  providerId: 'modrinth',
  reverse: false,
  ...overrides,
});

type FetchPage = (
  request: CatalogPageRequest,
  offset: number,
  limit: number,
) => Promise<CatalogPage<Item>>;

function Harness(props: {
  request: CatalogPageRequest;
  enabled: boolean;
  fetchPage: FetchPage;
  onState: (pager: PagedCatalog<Item>) => void;
}) {
  const pager = usePagedCatalog<Item>({
    request: props.request,
    enabled: props.enabled,
    pageSize: 50,
    fetchPage: props.fetchPage,
    itemId: (entry) => entry.project_id,
  });
  props.onState(pager);
  return createElement('div', { 'data-testid': 'count' }, pager.items.length);
}

describe('usePagedCatalog', () => {
  let container: HTMLDivElement;
  let root: Root;
  let latest: PagedCatalog<Item>;

  beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    container = document.createElement('div');
    document.body.appendChild(container);
    root = createRoot(container);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    container.remove();
  });

  async function render(
    fetchPage: FetchPage,
    options: { request?: CatalogPageRequest; enabled?: boolean } = {},
  ) {
    await act(async () => {
      root.render(
        createElement(Harness, {
          request: options.request ?? request(),
          enabled: options.enabled ?? true,
          fetchPage,
          onState: (pager: PagedCatalog<Item>) => {
            latest = pager;
          },
        }),
      );
    });
  }

  it('loads 120 results across multiple pages without loss or duplicates', async () => {
    const calls: number[] = [];
    const fetchPage = vi.fn(async (_req: CatalogPageRequest, offset: number) => {
      calls.push(offset);
      if (offset === 0) return page(0, 50, 120);
      if (offset === 50) return page(50, 50, 120);
      if (offset === 100) return page(100, 20, 120);
      return page(offset, 0, 120);
    });

    await render(fetchPage);
    expect(latest.items).toHaveLength(50);
    expect(latest.hasMore).toBe(true);

    await act(async () => latest.loadMore());
    expect(latest.items).toHaveLength(100);
    expect(latest.hasMore).toBe(true);

    await act(async () => latest.loadMore());
    expect(latest.items).toHaveLength(120);
    expect(latest.hasMore).toBe(false);
    expect(new Set(latest.items.map((entry) => entry.project_id)).size).toBe(120);
    expect(latest.items[0].project_id).toBe('p0');
    expect(latest.items[119].project_id).toBe('p119');

    // The list is complete: further triggers must not request anything.
    await act(async () => latest.loadMore());
    expect(calls).toEqual([0, 50, 100]);
  });

  it('does not treat a short intermediate page as the end of the list', async () => {
    const calls: number[] = [];
    const fetchPage = vi.fn(async (_req: CatalogPageRequest, offset: number) => {
      calls.push(offset);
      if (offset === 0) return page(0, 50, 120);
      // Some providers return fewer rows than the requested page size while
      // more results still exist.
      if (offset === 50) return page(50, 30, 120);
      if (offset === 80) return page(80, 40, 120);
      return page(offset, 0, 120);
    });

    await render(fetchPage);
    await act(async () => latest.loadMore());

    expect(latest.items).toHaveLength(80);
    expect(latest.hasMore).toBe(true);
    expect(calls).toEqual([0, 50]);

    await act(async () => latest.loadMore());
    expect(latest.items).toHaveLength(120);
    expect(latest.hasMore).toBe(false);
    expect(calls).toEqual([0, 50, 80]);
  });

  it('stops on the real last page and cancels an empty page', async () => {
    const fetchPage = vi.fn(async (_req: CatalogPageRequest, offset: number) => {
      if (offset === 0) return page(0, 50, 200);
      if (offset === 50) return page(50, 0, 200);
      return page(offset, 50, 200);
    });

    await render(fetchPage);
    await act(async () => latest.loadMore());

    expect(latest.items).toHaveLength(50);
    expect(latest.hasMore).toBe(false);
    expect(latest.error).toBeNull();

    await act(async () => latest.loadMore());
    expect(fetchPage).toHaveBeenCalledTimes(2);
  });

  it('keeps the failed offset and retries the same page after an error', async () => {
    const calls: number[] = [];
    let failOnce = true;
    const fetchPage = vi.fn(async (_req: CatalogPageRequest, offset: number) => {
      calls.push(offset);
      if (offset === 0) return page(0, 50, 100);
      if (failOnce) {
        failOnce = false;
        throw new Error('temporary network failure');
      }
      return page(50, 50, 100);
    });

    await render(fetchPage);
    await act(async () => latest.loadMore());

    expect(latest.items).toHaveLength(50);
    expect(latest.hasMore).toBe(true);
    expect(latest.error).toContain('temporary network failure');
    expect(calls).toEqual([0, 50]);

    await act(async () => latest.retry());
    expect(latest.items).toHaveLength(100);
    expect(latest.hasMore).toBe(false);
    expect(latest.error).toBeNull();
    expect(calls).toEqual([0, 50, 50]);
  });

  it('retries the first page when the initial request failed', async () => {
    let failOnce = true;
    const calls: number[] = [];
    const fetchPage = vi.fn(async (_req: CatalogPageRequest, offset: number) => {
      calls.push(offset);
      if (failOnce) {
        failOnce = false;
        throw new Error('catalog unavailable');
      }
      return page(0, 50, 100);
    });

    await render(fetchPage);
    expect(latest.items).toEqual([]);
    expect(latest.loading).toBe(false);
    expect(latest.error).toContain('catalog unavailable');
    expect(latest.hasMore).toBe(true);

    await act(async () => latest.retry());
    expect(latest.items).toHaveLength(50);
    expect(latest.error).toBeNull();
    expect(latest.hasMore).toBe(true);
    expect(calls).toEqual([0, 0]);
  });

  it('ignores a page that resolves after the search request changed', async () => {
    const oldPage = deferred<CatalogPage<Item>>();
    const newPage = deferred<CatalogPage<Item>>();
    const queries: string[] = [];
    const fetchPage = vi.fn((req: CatalogPageRequest, offset: number) => {
      queries.push(`${req.query}:${offset}`);
      if (req.query === 'old') {
        if (offset === 0) return Promise.resolve(page(0, 50, 100));
        return oldPage.promise;
      }
      return newPage.promise;
    });

    await render(fetchPage, { request: request({ mode: 'search', query: 'old' }) });
    await act(async () => latest.loadMore());

    // The user types a new query while the old next page is still in flight.
    await act(async () => {
      root.render(
        createElement(Harness, {
          request: request({ mode: 'search', query: 'new' }),
          enabled: true,
          fetchPage,
          onState: (pager: PagedCatalog<Item>) => {
            latest = pager;
          },
        }),
      );
    });

    // The stale response arrives late and must not touch the new list.
    await act(async () => {
      oldPage.resolve(page(50, 50, 100));
      await oldPage.promise;
    });
    expect(latest.items).toEqual([]);
    expect(latest.loading).toBe(true);
    expect(latest.error).toBeNull();

    await act(async () => {
      newPage.resolve(page(500, 50, 60));
      await newPage.promise;
    });
    expect(latest.items.map((entry) => entry.project_id)).toEqual(
      Array.from({ length: 50 }, (_, index) => `p${500 + index}`),
    );
    expect(latest.items.map((entry) => entry.project_id)).not.toContain('p50');
    expect(latest.items.map((entry) => entry.project_id)).not.toContain('p99');
    expect(queries).toEqual(['old:0', 'old:50', 'new:0']);
  });

  it('allows only one in-flight request for the same page', async () => {
    const secondPage = deferred<CatalogPage<Item>>();
    const calls: number[] = [];
    const fetchPage = vi.fn((_req: CatalogPageRequest, offset: number) => {
      calls.push(offset);
      if (offset === 0) return Promise.resolve(page(0, 50, 200));
      return secondPage.promise;
    });

    await render(fetchPage);
    await act(async () => {
      latest.loadMore();
      latest.loadMore();
      latest.loadMore();
    });

    expect(calls).toEqual([0, 50]);

    await act(async () => {
      secondPage.resolve(page(50, 50, 200));
      await secondPage.promise;
    });
    expect(latest.items).toHaveLength(100);
    expect(calls).toEqual([0, 50]);

    await act(async () => latest.loadMore());
    expect(calls).toEqual([0, 50, 100]);
  });

  it('deduplicates overlapping pages but still advances by the raw page length', async () => {
    const fetchPage = vi.fn(async (_req: CatalogPageRequest, offset: number) => {
      if (offset === 0) return page(0, 50, 120);
      // 40 duplicate ids plus 10 new ones.
      return {
        hits: [
          ...Array.from({ length: 40 }, (_, index) => item(index)),
          ...Array.from({ length: 10 }, (_, index) => item(50 + index)),
        ],
        total_hits: 120,
      };
    });

    await render(fetchPage);
    await act(async () => latest.loadMore());

    expect(latest.items).toHaveLength(60);
    expect(new Set(latest.items.map((entry) => entry.project_id)).size).toBe(60);
    expect(latest.hasMore).toBe(true);
  });

  it('pages an oldest-first list backwards from the real total', async () => {
    const calls: number[] = [];
    const fetchPage = vi.fn(async (_req: CatalogPageRequest, offset: number) => {
      calls.push(offset);
      if (offset === 0) return page(0, 50, 120);
      if (offset === 70) return page(70, 50, 120);
      if (offset === 20) return page(20, 50, 120);
      return page(offset, 0, 120);
    });

    await render(fetchPage, { request: request({ reverse: true }) });
    expect(calls).toEqual([0, 70]);
    expect(latest.items).toHaveLength(50);
    expect(latest.items[0].project_id).toBe('p119');
    expect(latest.items[49].project_id).toBe('p70');

    await act(async () => latest.loadMore());
    expect(calls).toEqual([0, 70, 20]);
    await act(async () => latest.loadMore());
    expect(calls).toEqual([0, 70, 20, 0]);

    expect(latest.items).toHaveLength(120);
    expect(new Set(latest.items.map((entry) => entry.project_id)).size).toBe(120);
    expect(latest.items[0].project_id).toBe('p119');
    expect(latest.items[119].project_id).toBe('p0');
    expect(latest.hasMore).toBe(false);
  });

  it('reloads when the filter changes and discards the previous list', async () => {
    const calls: Array<{ index: string; offset: number }> = [];
    const fetchPage = vi.fn(async (req: CatalogPageRequest, offset: number) => {
      calls.push({ index: req.index, offset });
      return page(req.index === 'newest' ? 100 : 0, 50, 300);
    });

    await render(fetchPage, { request: request({ index: 'downloads' }) });
    expect(latest.items[0].project_id).toBe('p0');

    await act(async () => {
      root.render(
        createElement(Harness, {
          request: request({ index: 'newest' }),
          enabled: true,
          fetchPage,
          onState: (pager: PagedCatalog<Item>) => {
            latest = pager;
          },
        }),
      );
    });

    expect(latest.items[0].project_id).toBe('p100');
    expect(calls[calls.length - 1]).toEqual({ index: 'newest', offset: 0 });
  });
});
