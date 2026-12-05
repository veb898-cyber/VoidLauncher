import { useCallback, useEffect, useRef, useState } from 'react';

/**
 * One catalog request. `reverse` implements Modrinth's "oldest" mode: the API
 * has no ascending index, so the first page is fetched to learn the total and
 * the remaining pages are requested from the end backwards.
 */
export interface CatalogPageRequest {
  mode: 'popular' | 'search';
  query: string;
  projectType: string;
  mcVersion: string | null;
  loader: string | null;
  index: string;
  providerId: string;
  reverse: boolean;
}

/** The fields of a provider page the pager actually needs. */
export interface CatalogPage<T> {
  hits: T[];
  total_hits?: number | null;
}

export interface PagedCatalog<T> {
  items: T[];
  loading: boolean;
  loadingMore: boolean;
  error: string | null;
  hasMore: boolean;
  total: number | null;
  /** Increments after every successfully applied page (even a deduplicated one). */
  loadedPages: number;
  /** Load the next page once; concurrent/duplicate calls are ignored. */
  loadMore: () => void;
  /** Retry the failed page (or the first page when the list is empty). */
  retry: () => void;
}

function normalizeTotal(total: number | null | undefined): number | null {
  return typeof total === 'number' && Number.isFinite(total) && total >= 0
    ? total
    : null;
}

function forwardHasMore(
  nextOffset: number,
  hitsLength: number,
  total: number | null,
  pageSize: number,
): boolean {
  if (hitsLength === 0) return false;
  // Prefer the provider's own count. A short page is not proof of the end:
  // CurseForge and filtered Modrinth searches can return fewer rows than
  // requested while more pages still exist.
  if (total != null && total > 0) return nextOffset < total;
  return hitsLength >= pageSize;
}

function errorMessage(error: unknown): string {
  if (error instanceof Error && error.message) return error.message;
  return String(error);
}

/**
 * Paged catalog loader shared by the popular and search lists.
 *
 * Guarantees:
 * - at most one request for the active query is in flight (the guard is a
 *   ref, so two triggers in the same render cannot both pass);
 * - changing the request (query/filter/provider/sort) starts a new
 *   generation; a late response from the old one is ignored and cannot clear
 *   the new list's loading flags;
 * - the end of the list comes from `total_hits` when the provider supplies it,
 *   not from an arbitrary page length;
 * - a failed page keeps the current items and the offset, surfaces an error
 *   and waits for an explicit retry instead of hot-looping the same request.
 */
export function usePagedCatalog<T>(options: {
  request: CatalogPageRequest;
  enabled: boolean;
  pageSize: number;
  fetchPage: (
    request: CatalogPageRequest,
    offset: number,
    limit: number,
  ) => Promise<CatalogPage<T>>;
  itemId: (item: T) => string;
}): PagedCatalog<T> {
  const { request, enabled, pageSize, fetchPage, itemId } = options;

  const [items, setItems] = useState<T[]>([]);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [hasMore, setHasMore] = useState(true);
  const [total, setTotal] = useState<number | null>(null);
  const [loadedPages, setLoadedPages] = useState(0);
  const [reloadToken, setReloadToken] = useState(0);

  const requestRef = useRef(request);
  requestRef.current = request;
  const enabledRef = useRef(enabled);
  enabledRef.current = enabled;
  const fetchPageRef = useRef(fetchPage);
  fetchPageRef.current = fetchPage;
  const itemIdRef = useRef(itemId);
  itemIdRef.current = itemId;
  const pageSizeRef = useRef(pageSize);
  pageSizeRef.current = pageSize;

  const itemsRef = useRef<T[]>([]);
  const offsetRef = useRef(0);
  const hasMoreRef = useRef(true);
  const totalRef = useRef<number | null>(null);
  const errorRef = useRef<string | null>(null);
  const loadingRef = useRef(false);
  const inFlightRef = useRef(false);
  const generationRef = useRef(0);

  const replaceItems = useCallback((next: T[]) => {
    itemsRef.current = next;
    setItems(next);
  }, []);

  const appendUnique = useCallback((hits: T[]) => {
    if (hits.length === 0) return;
    const seen = new Set(itemsRef.current.map((item) => itemIdRef.current(item)));
    const fresh = hits.filter((item) => {
      const id = itemIdRef.current(item);
      if (seen.has(id)) return false;
      seen.add(id);
      return true;
    });
    if (fresh.length === 0) return;
    const next = [...itemsRef.current, ...fresh];
    itemsRef.current = next;
    setItems(next);
  }, []);

  const runInitialLoad = useCallback(
    async (generation: number) => {
      const currentRequest = requestRef.current;
      const size = pageSizeRef.current;
      loadingRef.current = true;
      inFlightRef.current = true;
      setLoading(true);
      try {
        const first = await fetchPageRef.current(currentRequest, 0, size);
        if (generation !== generationRef.current) return;

        let hits = first.hits ?? [];
        let nextTotal = normalizeTotal(first.total_hits);
        let more: boolean;
        let nextOffset: number;

        if (currentRequest.reverse) {
          const knownTotal = nextTotal != null && nextTotal > 0 ? nextTotal : null;
          if (knownTotal != null && knownTotal > size) {
            const lastOffset = Math.max(0, knownTotal - size);
            const page = lastOffset > 0
              ? await fetchPageRef.current(currentRequest, lastOffset, size)
              : first;
            if (generation !== generationRef.current) return;
            hits = page.hits ?? [];
            nextTotal = normalizeTotal(page.total_hits) ?? knownTotal;
            nextOffset = Math.max(0, lastOffset - size);
            more = lastOffset > 0 && hits.length > 0;
          } else {
            // The whole list fits in one page (or the provider gave no
            // total): show it as a single oldest-first page.
            nextOffset = 0;
            more = false;
          }
          hits = [...hits].reverse();
        } else {
          nextOffset = hits.length;
          more = forwardHasMore(nextOffset, hits.length, nextTotal, size);
        }

        if (hits.length === 0) more = false;
        const seen = new Set<string>();
        const unique = hits.filter((item) => {
          const id = itemIdRef.current(item);
          if (seen.has(id)) return false;
          seen.add(id);
          return true;
        });
        offsetRef.current = nextOffset;
        hasMoreRef.current = more;
        totalRef.current = nextTotal;
        errorRef.current = null;
        setTotal(nextTotal);
        setHasMore(more);
        setError(null);
        replaceItems(unique);
        setLoadedPages(1);
      } catch (caught) {
        if (generation !== generationRef.current) return;
        const message = errorMessage(caught);
        errorRef.current = message;
        setError(message);
        // Keep hasMore true: the empty state becomes a Retry action for the
        // first page instead of a permanent "no results".
        hasMoreRef.current = true;
        setHasMore(true);
        replaceItems([]);
      } finally {
        if (generation === generationRef.current) {
          loadingRef.current = false;
          inFlightRef.current = false;
          setLoading(false);
        }
      }
    },
    [replaceItems],
  );

  const requestKey = [
    enabled ? '1' : '0',
    request.mode,
    request.query,
    request.projectType,
    request.mcVersion ?? '',
    request.loader ?? '',
    request.index,
    request.providerId,
    request.reverse ? '1' : '0',
    String(pageSize),
  ].join('\u0000');

  useEffect(() => {
    const generation = ++generationRef.current;
    inFlightRef.current = false;
    loadingRef.current = false;
    offsetRef.current = 0;
    hasMoreRef.current = true;
    totalRef.current = null;
    errorRef.current = null;
    replaceItems([]);
    setTotal(null);
    setHasMore(true);
    setError(null);
    setLoading(false);
    setLoadingMore(false);
    setLoadedPages(0);
    if (enabledRef.current) {
      void runInitialLoad(generation);
    }
    // requestKey is the serialized identity of every request field.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [requestKey, reloadToken, replaceItems, runInitialLoad]);

  const loadMoreInternal = useCallback(async () => {
    if (
      !enabledRef.current
      || inFlightRef.current
      || loadingRef.current
      || !hasMoreRef.current
      || errorRef.current
    ) {
      return;
    }
    const generation = generationRef.current;
    const currentRequest = requestRef.current;
    const size = pageSizeRef.current;
    const requestedOffset = offsetRef.current;
    inFlightRef.current = true;
    setLoadingMore(true);
    try {
      const page = await fetchPageRef.current(currentRequest, requestedOffset, size);
      if (generation !== generationRef.current) return;

      const raw = page.hits ?? [];
      const nextTotal = normalizeTotal(page.total_hits) ?? totalRef.current;
      if (currentRequest.reverse) {
        appendUnique([...raw].reverse());
        offsetRef.current = Math.max(0, requestedOffset - size);
        hasMoreRef.current = raw.length > 0 && requestedOffset > 0;
      } else {
        appendUnique(raw);
        const nextOffset = requestedOffset + raw.length;
        offsetRef.current = nextOffset;
        hasMoreRef.current = forwardHasMore(nextOffset, raw.length, nextTotal, size);
      }
      totalRef.current = nextTotal;
      errorRef.current = null;
      setTotal(nextTotal);
      setHasMore(hasMoreRef.current);
      setError(null);
      setLoadedPages((value) => value + 1);
    } catch (caught) {
      if (generation === generationRef.current) {
        const message = errorMessage(caught);
        errorRef.current = message;
        setError(message);
        // Keep the offset and hasMore untouched so retry requests exactly the
        // page that failed.
      }
    } finally {
      if (generation === generationRef.current) {
        inFlightRef.current = false;
        setLoadingMore(false);
      }
    }
  }, [appendUnique]);

  const loadMore = useCallback(() => {
    void loadMoreInternal();
  }, [loadMoreInternal]);

  const retry = useCallback(() => {
    if (!errorRef.current) return;
    errorRef.current = null;
    setError(null);
    if (itemsRef.current.length === 0) {
      setReloadToken((value) => value + 1);
    } else {
      void loadMoreInternal();
    }
  }, [loadMoreInternal]);

  return {
    items,
    loading,
    loadingMore,
    error,
    hasMore,
    total,
    loadedPages,
    loadMore,
    retry,
  };
}
