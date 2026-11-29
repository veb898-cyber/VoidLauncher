import { useState, useEffect, useCallback, useMemo, useRef } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Search, ArrowLeft, Package, ArrowUpDown, Star, Calendar, X, Check, Download, AlertTriangle } from 'lucide-react';
import { Button } from '../ui/Button';
import { ConfirmDialog } from '../ui/ConfirmDialog';
import { Modal } from '../ui/Modal';
import { SlidingTabs } from '../ui/SlidingTabs';
import { addToast } from '../ui/Toast';
import { SnakeSpinner } from '../ui/SnakeSpinner';
import { EmptyState } from '../ui/EmptyState';
import { ResultListSkeleton } from '../ui/ResultListSkeleton';
import { useT } from '../../lib/i18n';
import { openUrl } from '@tauri-apps/plugin-opener';
import { useBrowserGuardStore } from '../../stores/browserGuardStore';
import { renderMarkdownToHtml, hydrateRemoteImages } from '../../lib/markdown';
import { RemoteIcon } from '../../lib/remoteImage';
import {
  getProvider,
  isCurrentProviderRequest,
  readContentProviderPreference,
  writeContentProviderPreference,
  type ProviderId,
  type ProviderProject,
  type ProviderRequestToken,
  type ProviderVersion,
} from '../../lib/contentProviders';
import { useSettingsStore } from '../../stores/settingsStore';
import { batchImportToastType } from '../../lib/localImport';
import { canInstallAfterCompatibilityReview } from '../../lib/installCompatibility';
import { formatBytes } from '../../lib/format';
import {
  fileProgressPercent,
  type FileProgressPayload,
} from '../../lib/downloadProgress';
import {
  applyCardChunk,
  cardIsIndeterminate,
  cardPercent,
  completeCard,
  downloadCardKey,
  failCard,
  initialDownloadCards,
  overallDownloadPercent,
  startCard,
  type DownloadCardMap,
} from '../../lib/downloadCards';
import {
  mergeResolvedSelection,
  pinSameProjectVersion,
  removeProject,
} from '../../lib/contentSelection';
import {
  applyVersionChanges,
  buildConflictIndex,
  candidateDependencyStatus,
  conflictItemKey,
  conflictProjectKey,
  planConflictResolution,
  pruneConflicts,
  withVersion,
  type ConflictAutoPlan,
  type ContentConflict,
} from '../../lib/contentConflicts';
import { installCompletionAction, returnToInstalledContent } from '../../lib/contentInstallFlow';

type Hit = ProviderProject;

/** Unique per install attempt, echoed by the backend on every progress event. */
let installRequestSeq = 0;
function nextInstallRequestId(): string {
  installRequestSeq += 1;
  const nonce = Math.random().toString(36).slice(2, 8);
  return `content-${Date.now().toString(36)}-${installRequestSeq.toString(36)}-${nonce}`;
}

export interface SelectedItem {
  name: string;
  iconUrl?: string;
  downloadUrl: string;
  filename: string;
  source: string;
  projectId: string;
  /** Pinned version id — feeds the dependency resolver and the sidecar
   *  written at install time. CurseForge ids are `cf:{project}:{file}`. */
  versionId?: string;
  versionName?: string;
  isDependency?: boolean;
  parentMod?: string;
  sha1?: string;
  /** CurseForge file id — required for the id-chain download. */
  fileId?: string;
  /** Provider-reported size when available (bytes). */
  size?: number;
}

/** Backend dependency-resolution payloads (cmd_resolve_dependencies). */
interface DepConflictReason {
  source_provider?: string;
  source_project_id: string;
  source_name: string;
  source_version_id?: string | null;
  requirement: string;
  requirement_version_id?: string | null;
  kind: string;
}
interface DepConflict {
  provider?: string;
  project_id: string;
  project_name: string;
  reasons: DepConflictReason[];
}
interface UnresolvedDep {
  provider?: string;
  project_id: string;
  project_name: string;
  source_provider?: string;
  source_project_id: string;
  source_name: string;
  reason: string;
}
interface PlanEntry {
  project_id: string;
  version_id: string;
  name: string;
  version_label: string;
  icon_url?: string | null;
  file: { url: string; filename: string; sha1?: string | null; file_id?: string | null; size?: number | null };
  depth: number;
  required_by: string[];
  is_root: boolean;
  /** `modrinth` / `curseforge` — set by the backend resolver. */
  provider?: string;
}
interface OptionalDep {
  provider?: string;
  project_id: string;
  name: string;
  source_name: string;
}
interface SkippedDep {
  provider?: string;
  project_id: string;
  name: string;
}
interface Resolution {
  install: PlanEntry[];
  conflicts: DepConflict[];
  optional: OptionalDep[];
  skipped: SkippedDep[];
  unresolved: UnresolvedDep[];
}

interface InstallCompatibilityFinding {
  code: string;
  status: 'confirmed' | 'potential' | 'unknown';
  source: string;
  basis: string;
  explanation: string;
  affectedFiles: string[];
  affectedModIds: string[];
}
interface InstallCompatibility {
  report: {
    complete: boolean;
    filesAnalyzed: number;
    findings: InstallCompatibilityFinding[];
    candidateMetadataWarnings: {
      candidateName: string;
      issue:
        | 'invalidPlanMetadata'
        | 'providerLookupFailed'
        | 'candidateUnavailable'
        | 'invalidChecksum'
        | 'downloadOrChecksumFailed'
        | 'cacheUnavailable'
        | 'cachePublishFailed';
    }[];
  };
  snapshotFingerprint: string;
}

/** A hung resolver must not block the confirm view forever: after this
 *  budget the Install button unlocks with an error toast (owner wave 25). */
const RESOLVE_TIMEOUT_MS = 60_000;

export type ContentType = 'mod' | 'resourcepack' | 'shader';

interface Props {
  instanceName: string;
  contentType: ContentType;
  mcVersion?: string | null;
  loader?: string | null;
  onClose: () => void;
  onInstalled: () => void | Promise<void>;
  /** Project IDs of mods/packs already installed on disk (verified slugs only). */
  installedProjectIds?: Set<string>;
}

type SortMode = 'downloads' | 'newest' | 'oldest';

const SUBFOLDER: Record<ContentType, string> = {
  mod: 'mods',
  resourcepack: 'resourcepacks',
  shader: 'shaderpacks',
};

const normalizeSlug = (s: string) => s.toLowerCase().replace(/_/g, '-');
const normalizeName = (s: string) => s.toLowerCase().replace(/[-_]+/g, ' ').replace(/\s+/g, ' ').trim();

export function ContentBrowser({ instanceName, contentType, mcVersion, loader, onClose, onInstalled, installedProjectIds }: Props) {
  const t = useT();
  const [query, setQuery] = useState('');
  const [results, setResults] = useState<Hit[]>([]);
  const [loading, setLoading] = useState(false);
  const [popular, setPopular] = useState<Hit[]>([]);
  const [selected, setSelected] = useState<Hit | null>(null);
  const [modDetail, setModDetail] = useState<any>(null);
  const mdBodyRef = useRef<HTMLDivElement | null>(null);
  const [loadingDetail, setLoadingDetail] = useState(false);
  // Re-route remote description images through the backend after render
  // (the webview alone has no proxy fallback).
  useEffect(() => {
    if (!loadingDetail) hydrateRemoteImages(mdBodyRef.current);
  }, [loadingDetail, modDetail]);
  const [versions, setVersions] = useState<any[]>([]);
  // Catalog provider (Modrinth / CurseForge). Each content type has its own
  // preference and starts on Modrinth; a CurseForge choice made in the mods
  // catalog must not leak into resource packs or shaders.
  const [providerId, setProviderId] = useState<ProviderId>(() =>
    readContentProviderPreference(contentType),
  );
  const provider = getProvider(providerId);
  // Provider switches advance a generation so an `addLatest` request that was
  // started against the old catalog can never mutate the new selection.
  const providerIdRef = useRef(providerId);
  providerIdRef.current = providerId;
  const providerGenRef = useRef(0);
  const changeProvider = useCallback((next: ProviderId) => {
    if (next === providerIdRef.current) return;
    providerIdRef.current = next;
    providerGenRef.current += 1;
    setProviderId(next);
    writeContentProviderPreference(contentType, next);
  }, [contentType]);
  const curseforgeApiKey = useSettingsStore((s) => s.config?.curseforge_api_key);
  const [sortMode, setSortMode] = useState<SortMode>('downloads');
  // Modrinth has no "oldest" index; we request newest and page backwards.
  // CurseForge supports ascending creation-date order, so it pages normally.
  const emulateOldest = providerId === 'modrinth' && sortMode === 'oldest';
  const sortIndex =
    providerId === 'curseforge'
      ? sortMode
      : sortMode === 'downloads'
        ? 'downloads'
        : 'newest';
  const [selectedItems, setSelectedItems] = useState<SelectedItem[]>([]);
  // Latest selection readable from async add handlers. Two "add" requests can
  // resolve out of order; appending to the render snapshot of either one used
  // to drop the other item from the cart.
  const selectedItemsRef = useRef<SelectedItem[]>([]);
  const commitSelectedItems = useCallback((next: SelectedItem[]) => {
    selectedItemsRef.current = next;
    setSelectedItems(next);
  }, []);
  const [addingId, setAddingId] = useState<string | null>(null);
  const [subView, setSubView] = useState<'search' | 'confirm'>('search');
  const [installing, setInstalling] = useState(false);
  const [downloadProgress, setDownloadProgress] = useState<number | null>(0);
  const [fileProgress, setFileProgress] = useState<FileProgressPayload | null>(null);
  const [downloadCards, setDownloadCards] = useState<DownloadCardMap>({});
  const downloadCardsRef = useRef<DownloadCardMap>({});
  const [downloadSummary, setDownloadSummary] = useState<{ success: number; failed: number } | null>(null);
  const activeFileRef = useRef<{
    key: string;
    requestId: string;
  } | null>(null);
  const batchFileMapRef = useRef(new Map<string, { key: string; fileName: string; size?: number }>());
  const installBusyRef = useRef(false);
  const [popularOffset, setPopularOffset] = useState(0);
  const [resultsOffset, setResultsOffset] = useState(0);
  const [hasMorePopular, setHasMorePopular] = useState(true);
  const [hasMoreResults, setHasMoreResults] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [versionLimit, setVersionLimit] = useState(20);
  const sentinelRef = useRef<HTMLDivElement | null>(null);
  const versionSentinelRef = useRef<HTMLDivElement | null>(null);
  const PAGE_SIZE = 50;
  const [showLeaveConfirm, setShowLeaveConfirm] = useState(false);
  const setPending = useBrowserGuardStore((s) => s.setPending);
  // Dependency-resolution output for the current selection: conflicts block
  // installation, unresolved entries only warn (stage 3, roadmap items 14-15).
  const [conflicts, setConflicts] = useState<DepConflict[]>([]);
  const [unresolved, setUnresolved] = useState<UnresolvedDep[]>([]);
  const [installCompatibility, setInstallCompatibility] = useState<InstallCompatibility | null>(null);
  const [installCompatibilityBusy, setInstallCompatibilityBusy] = useState(false);
  const [installCompatibilityError, setInstallCompatibilityError] = useState<string | null>(null);
  const [allowConfirmedConflicts, setAllowConfirmedConflicts] = useState(false);
  const installCompatibilityReqRef = useRef(0);
  const resolveReqRef = useRef(0);
  // Dependency resolution in flight: Install stays disabled with a spinner
  // until the graph arrives (owner wave 25 — the race used to let an install
  // start before its dependencies were known).
  const [resolving, setResolving] = useState(false);

  // ----- Conflict resolution UI -----
  const conflictIndex = useMemo(() => buildConflictIndex(conflicts), [conflicts]);
  const versionCacheRef = useRef<Record<string, ProviderVersion[]>>({});
  const [versionEditor, setVersionEditor] = useState<{
    key: string;
    item: SelectedItem;
    versions: ProviderVersion[];
    loading: boolean;
    error: string | null;
  } | null>(null);
  const [versionSearch, setVersionSearch] = useState('');
  const [autoFix, setAutoFix] = useState<ConflictAutoPlan<SelectedItem> | null>(null);
  const [autoFixBusy, setAutoFixBusy] = useState(false);
  const [autoFixError, setAutoFixError] = useState<string | null>(null);
  const autoFixReqRef = useRef(0);

  const TYPE_LABELS: Record<ContentType, string> = {
    mod: t('content.type_mod'),
    resourcepack: t('content.type_resourcepack'),
    shader: t('content.type_shader'),
  };

  // Same per-section wording as ContentManager: the field names what it
  // searches, and the button is the action ("Найти"), not a repeat of it.
  const SEARCH_PLACEHOLDERS: Record<ContentType, string> = {
    mod: t('content.search_placeholder_mod'),
    resourcepack: t('content.search_placeholder_resourcepack'),
    shader: t('content.search_placeholder_shader'),
  };

  const label = TYPE_LABELS[contentType];
  const subfolder = SUBFOLDER[contentType];
  const versionLoader = contentType === 'mod' ? (loader ?? null) : null;

  // Expose the selection count for the leave-guard (tab switches etc).
  // Cleanup resets it: any unmount that isn't guarded (e.g. sidebar nav)
  // or that happened after a confirmed leave must not keep a stale value.
  useEffect(() => {
    selectedItemsRef.current = selectedItems;
    setPending(selectedItems.length);
    return () => setPending(0);
  }, [selectedItems, setPending]);

  const commitDownloadCards = useCallback((next: DownloadCardMap) => {
    downloadCardsRef.current = next;
    setDownloadCards(next);
    const percent = overallDownloadPercent(next);
    setDownloadProgress(percent == null ? null : Math.round(percent));
  }, []);

  // Real byte progress for the file currently being installed. The backend
  // echoes the request id registered by this install command, so an unrelated
  // download with the same filename cannot move this pane's progress.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    listen<FileProgressPayload>('modpack_file_progress', (event) => {
      if (disposed) return;
      const active = activeFileRef.current;
      if (!active) return;
      const payload = event.payload;
      // The request id is unique per install attempt, so a same-named file in
      // another instance/project (or a late event from the previous attempt)
      // can never move this card's progress.
      if (payload.request_id !== active.requestId) return;
      setFileProgress(payload);
      commitDownloadCards(
        applyCardChunk(
          downloadCardsRef.current,
          active.key,
          payload.downloaded,
          payload.total,
        ),
      );
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [commitDownloadCards]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    listen<{ requestId: string }>('content_install_batch_item_started', ({ payload }) => {
      if (disposed) return;
      const item = batchFileMapRef.current.get(payload.requestId);
      if (!item) return;
      activeFileRef.current = { key: item.key, requestId: payload.requestId };
      setFileProgress({
        url: '',
        file_name: item.fileName,
        downloaded: 0,
        total: item.size && item.size > 0 ? item.size : null,
        request_id: payload.requestId,
      });
      commitDownloadCards(startCard(downloadCardsRef.current, item.key, item.size));
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [commitDownloadCards]);

  const requestLeave = () => {
    if (installing) return;
    if (selectedItems.length > 0) {
      setShowLeaveConfirm(true);
    } else {
      onClose();
    }
  };

  // Follow the per-content-type preference when the catalog changes (the
  // component may be reused while its parent switches tabs).
  useEffect(() => {
    const next = readContentProviderPreference(contentType);
    if (next === providerIdRef.current) return;
    providerIdRef.current = next;
    providerGenRef.current += 1;
    setProviderId(next);
  }, [contentType]);

  // Switching catalog: drop everything keyed by the old provider (ids,
  // selections, resolved plan) and start a fresh popular list. The reload
  // itself happens through loadPopular's own effect (providerId is a dep).
  useEffect(() => {
    ++popularReqRef.current;
    ++searchReqRef.current;
    ++resolveReqRef.current;
    ++detailReqRef.current;
    setQuery('');
    setResults([]);
    setPopular([]);
    setSelected(null);
    setVersions([]);
    setModDetail(null);
    setAddingId(null);
    commitSelectedItems([]);
    setConflicts([]);
    setUnresolved([]);
    setResolving(false);
    setResultsOffset(0);
    setPopularOffset(0);
    setHasMoreResults(true);
    setHasMorePopular(true);
    setSubView('search');
    setLoading(false);
    setLoadingMore(false);
    downloadCardsRef.current = {};
    setDownloadCards({});
    setDownloadSummary(null);
    setDownloadProgress(0);
    setFileProgress(null);
    setVersionEditor(null);
    setAutoFix(null);
    setAutoFixError(null);
    versionCacheRef.current = {};
    hadSearchRef.current = false;
  }, [contentType, providerId, commitSelectedItems]);

  // Sequence guards: a slow response from an outdated request (fast sort /
  // filter switching) must never overwrite fresher results.
  const popularReqRef = useRef(0);
  const searchReqRef = useRef(0);
  const detailReqRef = useRef(0);
  const searchTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const hadSearchRef = useRef(false);

  // A filter change rebuilds the results list, so the open description must
  // close with it: the project may not be part of the new results, and a late
  // detail response must not re-open the pane on top of a fresh list. The
  // provider switch has its own reset above; search resets it in
  // `runSearch`/`resetToPopular`.
  useEffect(() => {
    ++detailReqRef.current;
    setSelected(null);
    setModDetail(null);
    setVersions([]);
    setLoadingDetail(false);
    setVersionLimit(20);
  }, [sortMode, contentType, mcVersion, loader]);

  const loadPopular = useCallback(async () => {
    const reqId = ++popularReqRef.current;
    setLoading(true);
    setPopular([]);
    setPopularOffset(0);
    setHasMorePopular(true);
    try {
      const base = { projectType: contentType, mcVersion: mcVersion ?? null, loader: versionLoader, offset: 0, limit: PAGE_SIZE, index: sortIndex };
      let res = await provider.popular(base);
      if (reqId !== popularReqRef.current) return;
      if (emulateOldest) {
        const total = Math.max(res.total_hits ?? 0, 0);
        const lastOffset = Math.max(0, total - PAGE_SIZE);
        const page = lastOffset > 0
          ? await provider.popular({ ...base, offset: lastOffset })
          : res;
        if (reqId !== popularReqRef.current) return;
        const hits: Hit[] = [...((page.hits as Hit[]) || [])].reverse();
        setPopular(hits);
        setPopularOffset(Math.max(0, lastOffset - PAGE_SIZE));
        setHasMorePopular(lastOffset > 0);
      } else {
        const hits: Hit[] = res.hits || [];
        setPopular(hits);
        setPopularOffset(hits.length);
        setHasMorePopular(hits.length >= PAGE_SIZE);
      }
    } catch { }
    if (reqId === popularReqRef.current) setLoading(false);
  }, [contentType, mcVersion, versionLoader, sortIndex, emulateOldest, providerId]);

  const popularOffsetRef = useRef(0);
  popularOffsetRef.current = popularOffset;

  const loadMorePopular = useCallback(async () => {
    if (!hasMorePopular || loadingMore) return;
    const reqId = popularReqRef.current;
    setLoadingMore(true);
    const offset = popularOffsetRef.current;
    try {
      const res = await provider.popular({ projectType: contentType, mcVersion: mcVersion ?? null, loader: versionLoader, offset, limit: PAGE_SIZE, index: sortIndex });
      if (reqId !== popularReqRef.current) { setLoadingMore(false); return; }
      const raw: Hit[] = res.hits || [];
      const hits: Hit[] = emulateOldest ? [...raw].reverse() : raw;
      setPopular((prev) => {
        const seen = new Set(prev.map((h) => h.project_id));
        const fresh = hits.filter((h) => !seen.has(h.project_id));
        return [...prev, ...fresh];
      });
      if (emulateOldest) {
        const next = offset - PAGE_SIZE;
        setPopularOffset(Math.max(0, next));
        setHasMorePopular(offset > 0);
      } else {
        setPopularOffset(offset + hits.length);
        setHasMorePopular(hits.length >= PAGE_SIZE);
      }
    } catch { }
    setLoadingMore(false);
  }, [contentType, mcVersion, versionLoader, hasMorePopular, loadingMore, sortIndex, emulateOldest, providerId]);

  useEffect(() => { loadPopular(); }, [loadPopular]);

  const resetToPopular = useCallback(() => {
    // Clearing the search must return to the default "popular" list;
    // otherwise stale results would keep being displayed.
    hadSearchRef.current = false;
    ++searchReqRef.current;
    setResults([]);
    setResultsOffset(0);
    setHasMoreResults(true);
    setSelected(null);
    loadPopular();
  }, [loadPopular]);

  const runSearch = useCallback(async (rawQuery: string) => {
    const q = rawQuery.trim();
    if (!q) {
      resetToPopular();
      return;
    }
    hadSearchRef.current = true;
    const reqId = ++searchReqRef.current;
    setLoading(true);
    setResults([]);
    setResultsOffset(0);
    setHasMoreResults(true);
    setSelected(null);
    try {
      const base = { query: q, projectType: contentType, mcVersion: mcVersion ?? null, loader: versionLoader, offset: 0, limit: PAGE_SIZE, index: sortIndex };
      let res = await provider.search(q, base);
      if (reqId !== searchReqRef.current) return;
      if (emulateOldest) {
        const total = Math.max(res.total_hits ?? 0, 0);
        const lastOffset = Math.max(0, total - PAGE_SIZE);
        const page = lastOffset > 0
          ? await provider.search(q, { ...base, offset: lastOffset })
          : res;
        if (reqId !== searchReqRef.current) return;
        const hits: Hit[] = [...((page.hits as Hit[]) || [])].reverse();
        setResults(hits);
        setResultsOffset(Math.max(0, lastOffset - PAGE_SIZE));
        setHasMoreResults(lastOffset > 0);
      } else {
        const hits: Hit[] = res.hits || [];
        setResults(hits);
        setResultsOffset(hits.length);
        setHasMoreResults(hits.length >= PAGE_SIZE);
      }
    } catch (e: any) { addToast(t('content.search_error', { error: e.toString() }), 'error'); }
    if (reqId === searchReqRef.current) setLoading(false);
  }, [contentType, mcVersion, versionLoader, sortIndex, emulateOldest, provider, resetToPopular, t]);

  const handleSearch = () => {
    if (searchTimerRef.current !== null) {
      clearTimeout(searchTimerRef.current);
      searchTimerRef.current = null;
    }
    if (!query.trim()) {
      resetToPopular();
    } else {
      void runSearch(query);
    }
  };

  // Keep the debounce effect keyed to the text alone: sort/provider changes
  // already trigger their own immediate reload and must not reschedule it.
  const runSearchRef = useRef(runSearch);
  runSearchRef.current = runSearch;
  const resetToPopularRef = useRef(resetToPopular);
  resetToPopularRef.current = resetToPopular;

  // Search-as-you-type: one request after a short pause, not one per key.
  // Every query change invalidates an in-flight request immediately, so a
  // slow reply for the previous text cannot flash over the current field.
  useEffect(() => {
    if (searchTimerRef.current !== null) {
      clearTimeout(searchTimerRef.current);
      searchTimerRef.current = null;
    }
    if (!query.trim()) {
      if (hadSearchRef.current) resetToPopularRef.current();
      return;
    }
    ++searchReqRef.current;
    searchTimerRef.current = setTimeout(() => {
      searchTimerRef.current = null;
      void runSearchRef.current(query);
    }, 450);
    return () => {
      if (searchTimerRef.current !== null) {
        clearTimeout(searchTimerRef.current);
        searchTimerRef.current = null;
      }
    };
  }, [query]);

  const resultsOffsetRef = useRef(0);
  resultsOffsetRef.current = resultsOffset;

  const loadMoreResults = useCallback(async () => {
    if (!hasMoreResults || loadingMore || !query.trim()) return;
    const reqId = searchReqRef.current;
    setLoadingMore(true);
    const offset = resultsOffsetRef.current;
    try {
      const res = await provider.search(query, { projectType: contentType, mcVersion: mcVersion ?? null, loader: versionLoader, offset, limit: PAGE_SIZE, index: sortIndex });
      if (reqId !== searchReqRef.current) { setLoadingMore(false); return; }
      const raw: Hit[] = res.hits || [];
      const hits: Hit[] = emulateOldest ? [...raw].reverse() : raw;
      setResults((prev) => {
        const seen = new Set(prev.map((h) => h.project_id));
        const fresh = hits.filter((h) => !seen.has(h.project_id));
        return [...prev, ...fresh];
      });
      if (emulateOldest) {
        const next = offset - PAGE_SIZE;
        setResultsOffset(Math.max(0, next));
        setHasMoreResults(offset > 0);
      } else {
        setResultsOffset(offset + hits.length);
        setHasMoreResults(hits.length >= PAGE_SIZE);
      }
    } catch { }
    setLoadingMore(false);
  }, [contentType, mcVersion, versionLoader, query, hasMoreResults, loadingMore, sortIndex, emulateOldest, providerId]);

  const prevSortModeRef = useRef(sortMode);
  useEffect(() => {
    if (prevSortModeRef.current === sortMode) return;
    prevSortModeRef.current = sortMode;
    if (query.trim()) handleSearch(); else loadPopular();
  }, [sortMode]);

  useEffect(() => {
    const el = sentinelRef.current;
    if (!el) return;
    const obs = new IntersectionObserver((entries) => {
      const entry = entries[0];
      if (!entry.isIntersecting) return;
      if (loading || loadingMore) return;
      if (query.trim().length > 0) {
        loadMoreResults();
      } else {
        loadMorePopular();
      }
    }, { rootMargin: '200px' });
    obs.observe(el);
    return () => obs.disconnect();
  }, [loading, loadingMore, query, loadMoreResults, loadMorePopular]);

  // Version infinite scroll: load 20 more when reaching the bottom of the version list
  useEffect(() => {
    const el = versionSentinelRef.current;
    if (!el || !selected || versions.length <= versionLimit) return;
    const obs = new IntersectionObserver((entries) => {
      if (entries[0].isIntersecting) {
        setVersionLimit((prev) => Math.min(prev + 20, versions.length));
      }
    }, { rootMargin: '100px' });
    obs.observe(el);
    return () => obs.disconnect();
  }, [selected, versions, versionLimit]);

  const handleSelect = async (hit: Hit) => {
    // Rapid clicks between projects: only the LATEST selection may fill the
    // detail pane — a slower earlier response must not overwrite it.
    const reqId = ++detailReqRef.current;
    setSelected(hit);
    setLoadingDetail(true);
    setModDetail(null);
    setVersions([]);
    setVersionLimit(20);
    try {
      const [detail, vers] = await Promise.all([
        provider.getProject(hit.project_id),
        provider.getVersions(hit.project_id, mcVersion ?? null, versionLoader),
      ]);
      if (reqId !== detailReqRef.current) return;
      setModDetail(detail);
      setVersions(vers);
    } catch (e: any) {
      if (reqId !== detailReqRef.current) return;
      addToast(t('content.detail_error', { error: e.toString() }), 'error');
    }
    if (reqId === detailReqRef.current) setLoadingDetail(false);
  };

  const isInstalledInProvider = (id: string, slug?: string, title?: string) => {
    const installed = (key: string) => installedProjectIds?.has(key) ?? false;
    if (installed(`provider:${providerId}:${normalizeSlug(id)}`)) return true;
    if (slug && installed(`provider:${providerId}:${normalizeSlug(slug)}`)) return true;
    if (title) {
      if (installed(`name:${providerId}:${normalizeName(title)}`)) return true;
      if (installed(`name:${providerId}:${normalizeSlug(title)}`)) return true;
    }
    return false;
  };
  const isAdded = (id: string, slug?: string, title?: string) =>
    selectedItems.some(
      (m) => m.projectId === id && (m.source || 'modrinth') === providerId,
    )
    || isInstalledInProvider(id, slug, title);
  const isInstalled = (id: string, slug?: string, title?: string) =>
    isInstalledInProvider(id, slug, title);

  // Re-resolve the whole selection through the backend (stage 3, items 14-15):
  // the ordered plan replaces the list (projects deduplicated, dependencies
  // flagged), while conflicts and unresolved warnings refresh for the confirm
  // view. A request-id guard drops stale responses from rapid add/remove.
  // The call is raced against RESOLVE_TIMEOUT_MS (owner wave 25): a slow or
  // hung resolver reports an error and unlocks Install instead of leaving the
  // confirm view blocked forever.
  const applyResolution = async (items: SelectedItem[]) => {
    const roots = items
      .filter((m) => !m.isDependency && m.versionId)
      .map((m) => m.versionId as string);
    const reqId = ++resolveReqRef.current;
    if (roots.length === 0) {
      setConflicts([]);
      setUnresolved([]);
      setResolving(false);
      return;
    }
    setResolving(true);
    let timedOut = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const res = await Promise.race([
        invoke<Resolution>('cmd_resolve_dependencies', {
          instanceName,
          subfolder,
          rootVersionIds: roots,
          mcVersion: mcVersion ?? null,
          loader: versionLoader,
        }),
        new Promise<never>((_, reject) => {
          timer = setTimeout(() => {
            timedOut = true;
            reject(new Error('resolve-timeout'));
          }, RESOLVE_TIMEOUT_MS);
        }),
      ]);
      if (reqId !== resolveReqRef.current) return;
      const resolved = res.install.map((p) => ({
        name: p.name,
        iconUrl: p.icon_url ?? undefined,
        downloadUrl: p.file.url,
        filename: p.file.filename,
        source: p.provider === 'curseforge' ? 'curseforge' : 'modrinth',
        projectId: p.project_id,
        versionId: p.version_id,
        versionName: p.version_label,
        sha1: p.file.sha1 ?? undefined,
        fileId: p.file.file_id ?? undefined,
        size: p.file.size ?? undefined,
        isDependency: !p.is_root,
        parentMod: p.is_root ? undefined : (p.required_by[0] || undefined),
      }));
      // A resolver response must never replace the version the user pinned.
      // Dependencies are always taken from the plan; selected roots keep the
      // exact version/file the user chose.
      commitSelectedItems(mergeResolvedSelection(selectedItemsRef.current, resolved));
      setConflicts(res.conflicts);
      setUnresolved(res.unresolved);
    } catch (e: any) {
      if (reqId !== resolveReqRef.current) return;
      // Keep the current selection; the user can retry by re-adding. On
      // timeout the plan may be incomplete, so say that explicitly.
      addToast(
        timedOut
          ? t('content.deps_resolve_timeout')
          : t('content.deps_resolve_error', { error: e.toString() }),
        'error',
      );
    } finally {
      clearTimeout(timer);
      if (reqId === resolveReqRef.current) setResolving(false);
    }
  };

  // When an item is removed by hand, drop the conflict/warning entries it
  // caused instead of re-resolving the whole graph over the network. Project
  // ids are only unique inside a provider, so both halves must match.
  const pruneResolution = (projectId: string, provider: string) => {
    setConflicts((prev) => pruneConflicts(prev, provider, projectId));
    setUnresolved((prev) => prev.filter((u) =>
      !(u.source_project_id === projectId
        && (u.source_provider || 'modrinth') === provider)));
  };

  // ----- Conflict resolution actions -----
  const canChangeItemVersion = (item: SelectedItem) =>
    !item.isDependency && (item.source === 'modrinth' || item.source === 'curseforge');

  const loadProjectVersions = async (item: SelectedItem): Promise<ProviderVersion[]> => {
    const key = conflictItemKey(item);
    const cached = versionCacheRef.current[key];
    if (cached) return cached;
    const versions = await getProvider(item.source as ProviderId).getVersions(
      item.projectId,
      mcVersion ?? null,
      versionLoader,
    );
    versionCacheRef.current[key] = versions;
    return versions;
  };

  const openVersionEditor = async (item: SelectedItem) => {
    if (!canChangeItemVersion(item) || installing || resolving) return;
    const key = conflictItemKey(item);
    setVersionSearch('');
    const cached = versionCacheRef.current[key];
    setVersionEditor({
      key,
      item,
      versions: cached ?? [],
      loading: !cached,
      error: null,
    });
    if (cached) return;
    try {
      const versions = await loadProjectVersions(item);
      setVersionEditor((current) =>
        current && current.key === key
          ? { ...current, versions, loading: false }
          : current,
      );
    } catch (e: any) {
      setVersionEditor((current) =>
        current && current.key === key
          ? { ...current, loading: false, error: e?.toString?.() ?? String(e) }
          : current,
      );
    }
  };

  const chooseVersion = (version: ProviderVersion) => {
    if (!versionEditor) return;
    const key = versionEditor.key;
    const currentItem = selectedItemsRef.current.find(
      (item) => conflictItemKey(item) === key && !item.isDependency,
    );
    if (!currentItem) {
      setVersionEditor(null);
      return;
    }
    const updated = withVersion(currentItem, version);
    if (!updated) {
      addToast(t('content.version_no_file'), 'error');
      return;
    }
    const next = selectedItemsRef.current.map((item) =>
      conflictItemKey(item) === key && !item.isDependency ? updated : item,
    );
    commitSelectedItems(next);
    setVersionEditor(null);
    setAutoFixError(null);
    if (currentItem.versionId !== version.id) void applyResolution(next);
  };

  const removeSelectedProject = (provider: string | undefined, projectId: string) => {
    const next = removeProject(selectedItemsRef.current, provider, projectId);
    if (next.length === selectedItemsRef.current.length) return;
    ++resolveReqRef.current;
    commitSelectedItems(next);
    pruneResolution(projectId, provider || 'modrinth');
    setAutoFix(null);
    setAutoFixError(null);
    void applyResolution(next);
  };

  const prepareAutoFix = async () => {
    if (autoFixBusy || resolving || conflicts.length === 0) return;
    const requestId = ++autoFixReqRef.current;
    const snapshot = selectedItemsRef.current;
    setAutoFixBusy(true);
    setAutoFixError(null);
    setAutoFix(null);
    try {
      const versionsByProject: Record<string, ProviderVersion[]> = {};
      const targets = new Set(
        conflicts.map((conflict) => conflictProjectKey(conflict.provider, conflict.project_id)),
      );
      for (const key of targets) {
        const item = snapshot.find(
          (candidate) => conflictItemKey(candidate) === key && !candidate.isDependency,
        );
        if (!item) continue;
        try {
          versionsByProject[key] = await loadProjectVersions(item);
        } catch {
          // Missing provider data is reported by the planner, not guessed.
        }
      }
      if (
        requestId !== autoFixReqRef.current
        || selectedItemsRef.current !== snapshot
      ) {
        return;
      }
      const plan = planConflictResolution(
        conflicts as ContentConflict[],
        snapshot,
        versionsByProject,
      );
      if (plan.changes.length === 0 && plan.unresolved.length === 0) {
        setAutoFixError(t('content.conflict_auto_none'));
        return;
      }
      setAutoFix(plan);
      if (plan.changes.length === 0) {
        setAutoFixError(t('content.conflict_auto_none'));
      }
    } catch (e: any) {
      if (requestId === autoFixReqRef.current) {
        setAutoFixError(t('content.conflict_auto_error', { error: e?.toString?.() ?? String(e) }));
      }
    } finally {
      if (requestId === autoFixReqRef.current) setAutoFixBusy(false);
    }
  };

  const applyAutoFix = () => {
    if (!autoFix || autoFix.changes.length === 0) return;
    autoFixReqRef.current += 1;
    const next = applyVersionChanges(
      selectedItemsRef.current,
      autoFix.changes.map((change) => ({ key: change.key, version: change.version })),
    );
    commitSelectedItems(next);
    setAutoFix(null);
    setAutoFixError(null);
    void applyResolution(next);
  };

  const addLatest = async (hit: Hit) => {
    const request: ProviderRequestToken = {
      provider: providerId,
      generation: providerGenRef.current,
    };
    if (
      selectedItemsRef.current.some(
        (m) => m.projectId === hit.project_id && (m.source || 'modrinth') === providerId,
      )
      || isInstalled(hit.project_id, hit.slug, hit.title)
    ) {
      return;
    }
    setAddingId(hit.project_id);
    try {
      const vers = await provider.getVersions(hit.project_id, mcVersion ?? null, versionLoader);
      if (!isCurrentProviderRequest(request, {
        provider: providerIdRef.current,
        generation: providerGenRef.current,
      })) {
        setAddingId((current) => (current === hit.project_id ? null : current));
        return;
      }
      if (vers.length === 0) {
        addToast(t('content.no_compatible_version'), 'warning');
        setAddingId(null);
        return;
      }
      const v = vers[0];
      const file = v.files?.find((f) => f.primary) || v.files?.[0];
      if (file) {
        const item: SelectedItem = {
          name: hit.title,
          iconUrl: hit.icon_url ?? undefined,
          downloadUrl: file.url,
          filename: file.filename,
          source: providerId,
          projectId: hit.project_id,
          versionId: v.id,
          versionName: v.name || v.version_number,
          sha1: file.hashes?.sha1,
          fileId: file.file_id,
          size: file.size,
        };
        // Re-read the selection after the await: another add may have landed
        // while this one was fetching versions, and appending to the old
        // render snapshot would silently drop it.
        const latest = selectedItemsRef.current;
        if (
          latest.some(
            (m) => m.projectId === hit.project_id && (m.source || 'modrinth') === providerId,
          )
          || latest.some((m) => m.filename === item.filename)
        ) {
          return;
        }
        const next = [...latest, item];
        commitSelectedItems(next);
        await applyResolution(next);
      }
    } catch (e: any) { addToast(t('content.add_error', { error: e.toString() }), 'error'); }
    finally {
      // Every path (including the "already added while fetching" return)
      // must clear the spinner; leaving it set froze the Add button.
      setAddingId((current) => (current === hit.project_id ? null : current));
    }
  };

  const removeItem = (idx: number) => {
    const removed = selectedItemsRef.current[idx];
    const next = selectedItemsRef.current.filter((_, i) => i !== idx);
    ++resolveReqRef.current;
    commitSelectedItems(next);
    if (removed) {
      pruneResolution(removed.projectId, removed.source || 'modrinth');
    }
    setAutoFixError(null);
    void applyResolution(next);
  };

  const removeByProjectId = (projectId: string) => {
    removeSelectedProject(providerId, projectId);
  };

  const finishDownloadView = async () => {
    commitSelectedItems([]);
    downloadCardsRef.current = {};
    setDownloadCards({});
    setDownloadSummary(null);
    setDownloadProgress(0);
    setFileProgress(null);
    setSubView('search');
    await returnToInstalledContent(onInstalled, onClose);
  };

  const openInstallConfirmation = async () => {
    if (resolving || selectedItemsRef.current.length === 0) return;
    setSubView('confirm');
    setInstallCompatibility(null);
    setInstallCompatibilityError(null);
    setAllowConfirmedConflicts(false);
    const requestId = ++installCompatibilityReqRef.current;
    const candidates = selectedItemsRef.current.map((item) => ({
      project_id: item.projectId,
      version_id: item.versionId || '',
      name: item.name,
      version_label: item.versionName || '',
      icon_url: item.iconUrl || null,
      file: {
        url: item.downloadUrl,
        filename: item.filename,
        sha1: item.sha1 || null,
        file_id: item.fileId || null,
      },
      depth: 0,
      required_by: [],
      is_root: !item.isDependency,
      provider: item.source || 'modrinth',
    }));
    setInstallCompatibilityBusy(true);
    try {
      const result = await invoke<InstallCompatibility>('cmd_analyze_install_compatibility', {
        instanceName,
        candidates,
      });
      if (requestId === installCompatibilityReqRef.current) setInstallCompatibility(result);
    } catch (error: any) {
      if (requestId === installCompatibilityReqRef.current) {
        setInstallCompatibilityError(error?.toString?.() ?? String(error));
      }
    } finally {
      if (requestId === installCompatibilityReqRef.current) setInstallCompatibilityBusy(false);
    }
  };

  const handleDownloadAll = async () => {
    if (installBusyRef.current) return;
    if (!canInstallAfterCompatibilityReview(
      installCompatibility?.report.findings ?? null,
      installCompatibilityBusy,
      Boolean(installCompatibility?.snapshotFingerprint),
      allowConfirmedConflicts,
    ) || !installCompatibility) return;
    const items = selectedItemsRef.current;
    if (items.length === 0) return;
    installBusyRef.current = true;

    setInstalling(true);
    setDownloadSummary(null);
    setFileProgress(null);
    activeFileRef.current = null;
    const initialCards = initialDownloadCards(items);
    downloadCardsRef.current = initialCards;
    setDownloadCards(initialCards);
    const initialPercent = overallDownloadPercent(initialCards);
    setDownloadProgress(initialPercent == null ? null : Math.round(initialPercent));

    let success = 0;
    let failed = 0;
    let snapshotChanged = false;
    const requests = items.map((item) => {
      const key = downloadCardKey(item);
      const requestId = nextInstallRequestId();
      batchFileMapRef.current.set(requestId, { key, fileName: item.filename, size: item.size });
      return {
        downloadUrl: item.downloadUrl,
        fileName: item.filename,
        subfolder,
        projectId: item.projectId || null,
        projectName: item.name || null,
        versionId: item.versionId ?? null,
        versionNumber: item.versionName || null,
        provider: item.source || 'modrinth',
        expectedSha1: item.sha1 || '',
        fileId: item.fileId ?? null,
        requestId,
      };
    });
    try {
      const results = await invoke<Array<{
        success: boolean;
        fileName: string | null;
        error: string | null;
        snapshotChanged: boolean;
      }>>('cmd_download_compatibility_batch', {
        instanceName,
        expectedModSnapshot: installCompatibility.snapshotFingerprint,
        items: requests,
      });
      for (const [index, result] of results.entries()) {
        const item = items[index];
        const key = downloadCardKey(item);
        if (result.success) {
          success++;
          commitDownloadCards(completeCard(downloadCardsRef.current, key));
        } else {
          failed++;
          commitDownloadCards(failCard(downloadCardsRef.current, key));
          addToast(t('content.install_error', {
            name: item.name,
            error: result.error || t('content.install_compat_error', { error: 'Unknown error' }),
          }), 'error');
        }
        if (result.snapshotChanged) {
          snapshotChanged = true;
          break;
        }
      }
      if (results.length < items.length && !snapshotChanged) {
        failed += items.length - results.length;
        snapshotChanged = true;
      }
    } catch (error: any) {
      const message = error?.toString?.() ?? String(error);
      if (message.toLowerCase().includes('changed after compatibility review')) {
        snapshotChanged = true;
      } else {
        failed += items.length;
        addToast(t('content.install_error', { name: label, error: message }), 'error');
        for (const item of items) {
          commitDownloadCards(failCard(downloadCardsRef.current, downloadCardKey(item)));
        }
      }
    } finally {
      batchFileMapRef.current.clear();
      activeFileRef.current = null;
    }

    setFileProgress(null);
    setInstalling(false);
    if (snapshotChanged) {
      installBusyRef.current = false;
      setInstallCompatibility(null);
      setAllowConfirmedConflicts(false);
      setDownloadSummary(null);
      await openInstallConfirmation();
      return;
    }
    addToast(
      t('content.install_result', { success: success.toString(), failed: failed.toString() }),
      batchImportToastType(success, failed),
    );

    // Every command above has fully resolved: the file was downloaded,
    // verified (SHA1/zip magic), placed and its sidecar written. The list
    // refresh must finish before the browser closes so the new files are
    // already visible when the install pane disappears.
    if (installCompletionAction(success, failed) === 'return') {
      commitSelectedItems([]);
      downloadCardsRef.current = {};
      setDownloadCards({});
      setDownloadSummary(null);
      setDownloadProgress(0);
      setSubView('search');
      await returnToInstalledContent(onInstalled, onClose);
      installBusyRef.current = false;
      return;
    }

    // Partial/failed batch: keep the results (and per-card errors) on screen.
    // The Done button remains as the explicit exit for this exceptional path.
    setDownloadSummary({ success, failed });
    installBusyRef.current = false;
    void onInstalled();
  };

  const sortHits = (items: Hit[]): Hit[] => {
    if (sortMode === 'oldest') {
      return [...items].sort((a, b) => {
        const at = new Date(a.date_published || 0).getTime();
        const bt = new Date(b.date_published || 0).getTime();
        return at - bt;
      });
    }
    return items;
  };

  // A non-empty query must never fall back to the popular list: zero matches
  // has to say "nothing found" instead of silently showing popular mods as if
  // they were the search results.
  const displayHits = query.trim().length > 0 ? results : popular;

  const renderMarkdown = (text: string): string => renderMarkdownToHtml(text, providerId);

  const formatDownloads = (n?: number) => {
    if (n == null) return '';
    if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
    if (n >= 1_000) return `${(n / 1_000).toFixed(0)}K`;
    return String(n);
  };

  // Confirm view
  if (subView === 'confirm') {
    const direct = selectedItems.filter((m) => !m.isDependency);
    const deps = selectedItems.filter((m) => m.isDependency);
    const renderCardProgress = (item: SelectedItem) => {
      if (!installing && !downloadSummary) return null;
      const state = downloadCards[downloadCardKey(item)];
      if (!state) return null;
      const percent = cardPercent(state);
      const indeterminate = cardIsIndeterminate(state);
      const statusLabel = state.status === 'queued'
        ? t('content.download_queued')
        : state.status === 'downloading'
          ? t('content.download_active')
          : state.status === 'done'
            ? t('content.download_done')
            : t('content.download_failed');
      const color = state.status === 'error'
        ? 'var(--color-danger)'
        : state.status === 'done'
          ? 'var(--success)'
          : state.status === 'downloading'
            ? 'var(--primary)'
            : 'var(--text-tertiary)';
      const bytesLabel = state.downloaded > 0
        ? state.total != null && state.total > 0
          ? t('content.file_progress', {
              bytes: formatBytes(state.downloaded),
              total: formatBytes(state.total),
              percent: String(Math.round(percent ?? 0)),
            })
          : t('content.file_progress_unknown', { bytes: formatBytes(state.downloaded) })
        : null;
      return (
        <div style={{ marginTop: 6 }}>
          <div style={{ display: 'flex', justifyContent: 'space-between', gap: 'var(--space-sm)', fontSize: 'var(--font-size-xs)', color, marginBottom: 3 }}>
            <span>{statusLabel}</span>
            <span>{percent != null && state.status !== 'queued' ? `${Math.round(percent)}%` : ''}</span>
          </div>
          <div style={{ height: 4, background: 'var(--bg-tertiary)', borderRadius: 2, overflow: 'hidden' }}>
            <div style={{
              height: '100%',
              width: percent != null ? `${percent}%` : '100%',
              background: color,
              borderRadius: 2,
              transition: 'width 0.25s ease',
              animation: indeterminate ? 'indeterminate 1.2s ease-in-out infinite' : undefined,
            }} />
          </div>
          {bytesLabel && (
            <div style={{ fontSize: '11px', color: 'var(--text-tertiary)', marginTop: 3 }}>
              {bytesLabel}
            </div>
          )}
        </div>
      );
    };
    const renderSelectedCard = (item: SelectedItem, dependency: boolean) => {
      const itemKey = conflictItemKey(item);
      const link = conflictIndex[itemKey];
      const targetReasons = link?.targetReasons ?? [];
      const sourceLinks = link?.sourceLinks ?? [];
      const hasConflict = targetReasons.length > 0 || sourceLinks.length > 0;
      const conflictSourceOnly = sourceLinks.length > 0 && targetReasons.length === 0;
      const classNames = [
        'content-list-row',
        'content-download-card',
        dependency ? 'content-list-row--dep' : '',
        hasConflict ? 'content-download-card--conflict' : '',
        conflictSourceOnly ? 'content-download-card--conflict-source' : '',
      ].filter(Boolean).join(' ');
      return (
        <div
          key={itemKey}
          className={classNames}
          style={{
            display: 'flex',
            alignItems: 'flex-start',
            gap: 'var(--space-sm)',
            padding: '8px 12px',
            borderRadius: 'var(--radius-md)',
            marginBottom: 4,
          }}
        >
          <RemoteIcon url={item.iconUrl} letter={item.name.charAt(0)} size={28} radius={4} fontSize={11} />
          <div style={{ flex: 1, minWidth: 0 }}>
            <div className="content-download-card__title">
              <span style={{ fontWeight: 500, fontSize: 'var(--font-size-sm)' }}>{item.name}</span>
              {targetReasons.length > 0 && (
                <span className="content-conflict-badge content-conflict-badge--target">
                  <AlertTriangle size={10} aria-hidden="true" />
                  {t('content.conflict_version_badge')}
                </span>
              )}
              {sourceLinks.length > 0 && (
                <span className="content-conflict-badge content-conflict-badge--source">
                  <AlertTriangle size={10} aria-hidden="true" />
                  {t('content.conflict_dependency_badge')}
                </span>
              )}
            </div>
            <div className="content-version-line">
              <span style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)' }}>
                {item.versionName || item.versionId || item.filename} · {item.source}
              </span>
              {!dependency && !downloadSummary && canChangeItemVersion(item) && (
                <button
                  type="button"
                  className="content-version-link"
                  onClick={() => { void openVersionEditor(item); }}
                  disabled={installing || resolving}
                >
                  {t('content.change_version_btn')}
                </button>
              )}
            </div>
            {dependency && (
              <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)' }}>
                {t('content.dep_required_by', { parent: item.parentMod ?? '' })}
              </div>
            )}
            {renderCardProgress(item)}
          </div>
          {!downloadSummary && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => removeSelectedProject(item.source, item.projectId)}
              disabled={installing}
              style={{ alignSelf: 'center' }}
              aria-label={t('content.remove_item', { name: item.name })}
            >
              <X size={12} />
            </Button>
          )}
        </div>
      );
    };
    const editorQuery = versionSearch.trim().toLowerCase();
    const editorVersions = versionEditor
      ? versionEditor.versions.filter((version) => {
          if (!editorQuery) return true;
          return `${version.name} ${version.version_number} ${version.id}`
            .toLowerCase()
            .includes(editorQuery);
        })
      : [];
    const recommendedVersions = editorVersions.filter(
      (version) => !version.version_type || version.version_type === 'release',
    );
    const otherVersions = editorVersions.filter(
      (version) => !recommendedVersions.includes(version),
    );
    const editorConflictReasons = versionEditor
      ? (conflictIndex[versionEditor.key]?.targetReasons ?? [])
      : [];
    const versionChannelLabel = (version: ProviderVersion) => {
      if (version.version_type === 'beta') return t('content.version_channel_beta');
      if (version.version_type === 'alpha') return t('content.version_channel_alpha');
      if (version.version_type === 'release') return t('content.version_channel_release');
      return '';
    };
    const renderVersionOption = (version: ProviderVersion) => {
      const isCurrent = versionEditor?.item.versionId === version.id;
      const channel = versionChannelLabel(version);
      const dependencyStatus = candidateDependencyStatus(
        version.id,
        editorConflictReasons,
      );
      const requiredSources = dependencyStatus.kind === 'required'
        ? dependencyStatus.sources
        : [];
      const conflictSources = dependencyStatus.kind === 'conflict'
        ? dependencyStatus.sources
        : [];
      return (
        <button
          key={version.id}
          type="button"
          className={`content-version-row${isCurrent ? ' content-version-row--current' : ''}`}
          onClick={() => chooseVersion(version)}
          aria-pressed={isCurrent}
        >
          <span className="content-version-row__main">
            <span className="content-version-row__name">
              {version.name || version.version_number}
            </span>
            <span className="content-version-row__meta">
              {version.version_number}
              {version.game_versions?.length ? ` · ${version.game_versions.slice(0, 4).join(', ')}` : ''}
              {version.loaders?.length ? ` · ${version.loaders.join(' / ')}` : ''}
            </span>
            <span className="content-version-row__id">{version.id}</span>
            {conflictSources.length > 0 && (
              <span className="content-version-row__note">
                {t('content.version_conflict_note', {
                  sources: conflictSources.join(', '),
                })}
              </span>
            )}
          </span>
          <span className="content-version-row__badges">
            {channel && <span className={`content-version-channel content-version-channel--${version.version_type}`}>{channel}</span>}
            {dependencyStatus.kind === 'required' && (
              <span className="content-version-required">
                {requiredSources.length > 0
                  ? t('content.version_required_by', { sources: requiredSources.join(', ') })
                  : t('content.version_required_generic')}
              </span>
            )}
            {dependencyStatus.kind === 'conflict' && (
              <span className="content-version-conflict">
                {t('content.version_dependency_conflict')}
              </span>
            )}
            {isCurrent && <span className="content-version-current">{t('content.change_version_current')}</span>}
          </span>
        </button>
      );
    };
    return (
      <>
      <div className="content-confirm" style={{ flex: 1, display: 'flex', flexDirection: 'column', overflow: 'hidden' }}>
        <div style={{ padding: 'var(--space-md) var(--space-xl)', borderBottom: '1px solid var(--surface-border)', display: 'flex', alignItems: 'center', gap: 'var(--space-md)', flexShrink: 0 }}>
          <Button variant="ghost" size="sm" onClick={() => {
            if (downloadSummary) finishDownloadView();
            else setSubView('search');
          }} disabled={installing}><ArrowLeft size={16} /> {t('common.back')}</Button>
          <h2 style={{ margin: 0, fontSize: 'var(--font-size-lg)', fontWeight: 700, flex: 1 }}>{t('content.confirm_heading', { label, count: selectedItems.length.toString() })}</h2>
          {downloadSummary ? (
            <Button onClick={finishDownloadView}>
              <Check size={14} /> {t('content.download_finished_btn')}
            </Button>
          ) : (
            <Button onClick={handleDownloadAll} disabled={installing || resolving || !canInstallAfterCompatibilityReview(installCompatibility?.report.findings ?? null, installCompatibilityBusy, Boolean(installCompatibility?.snapshotFingerprint), allowConfirmedConflicts) || selectedItems.length === 0 || conflicts.length > 0} loading={installing || resolving || installCompatibilityBusy}>
              <Download size={14} /> {t('common.install')}
            </Button>
          )}
        </div>
        {(installing || downloadSummary) && (
          <div className="content-confirm__progress" style={{ margin: 'var(--space-md) var(--space-xl)', borderRadius: 'var(--radius-md)', padding: 'var(--space-md)' }}>
            <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 4, fontSize: 'var(--font-size-sm)' }}>
              <span>{downloadSummary
                ? (downloadSummary.failed > 0
                  ? t('content.download_overall_partial')
                  : t('content.download_overall_done'))
                : t('common.installing')}</span>
              <span>{downloadProgress != null ? `${downloadProgress}%` : ''}</span>
            </div>
            <div style={{ height: 4, background: 'var(--bg-tertiary)', borderRadius: 2, overflow: 'hidden' }}>
              <div style={{
                height: '100%',
                width: downloadProgress != null ? `${downloadProgress}%` : '100%',
                background: downloadSummary && downloadSummary.failed > 0
                  ? 'var(--warning)'
                  : 'var(--primary)',
                borderRadius: 2,
                transition: 'width 0.3s',
                animation: downloadProgress == null ? 'indeterminate 1.2s ease-in-out infinite' : undefined,
              }} />
            </div>
            {fileProgress && (
              <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', marginTop: 4 }}>
                {fileProgress.total != null && fileProgress.total > 0
                  ? t('content.file_progress', {
                      bytes: formatBytes(fileProgress.downloaded),
                      total: formatBytes(fileProgress.total),
                      percent: String(Math.round(
                        fileProgressPercent(fileProgress.downloaded, fileProgress.total) ?? 0,
                      )),
                    })
                  : t('content.file_progress_unknown', {
                      bytes: formatBytes(fileProgress.downloaded),
                    })}
              </div>
            )}
            <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', marginTop: 4 }}>
              {!downloadSummary && t('content.install_keep_open')}
            </div>
            {downloadSummary && (
              <div style={{ fontSize: 'var(--font-size-xs)', color: downloadSummary.failed > 0 ? 'var(--warning)' : 'var(--success)', marginTop: 4 }}>
                {t('content.install_result', {
                  success: downloadSummary.success.toString(),
                  failed: downloadSummary.failed.toString(),
                })}
              </div>
            )}
          </div>
        )}
        <div style={{ flex: 1, overflowY: 'auto', padding: 'var(--space-md) var(--space-xl)' }}>
          {/* Blocking conflict report (stage 3, item 15): installation is
              disabled until the conflicting item leaves the selection. */}
          {conflicts.length > 0 && (
            <div className="content-conflict-report" role="region" aria-label={t('content.deps_conflict_heading')}>
              <div className="content-conflict-report__head">
                <span className="content-conflict-report__title">
                  <AlertTriangle size={14} aria-hidden="true" />
                  {t('content.deps_conflict_heading')}
                </span>
                <span className="content-conflict-count">
                  {t('content.conflict_count', { count: conflicts.length.toString() })}
                </span>
                <div className="content-conflict-report__actions">
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => { void prepareAutoFix(); }}
                    loading={autoFixBusy}
                    disabled={autoFixBusy || resolving || installing}
                  >
                    {t('content.conflict_auto_btn')}
                  </Button>
                </div>
              </div>
              {autoFixError && (
                <div className="content-conflict-auto-note" role="status">{autoFixError}</div>
              )}
              {conflicts.map((c) => {
                const targetKey = conflictProjectKey(c.provider, c.project_id);
                return (
                  <div key={targetKey} className="content-conflict-entry">
                    <div className="content-conflict-entry__title">
                      {c.project_name || c.project_id}
                    </div>
                    {c.reasons.map((r, i) => (
                      <div key={`${targetKey}-reason-${i}`} className="content-conflict-entry__reason">
                        <span>
                          {r.kind === 'incompatible'
                            ? t('content.conflict_incompatible', { name: c.project_name || c.project_id, source: r.source_name })
                            : t('content.conflict_version', { source: r.source_name, name: c.project_name || c.project_id, requirement: r.requirement })}
                        </span>
                      </div>
                    ))}
                  </div>
                );
              })}
            </div>
          )}
          {/* Unresolved required dependencies: warn, but do not block. */}
          {unresolved.length > 0 && (
            <div style={{ marginBottom: 'var(--space-lg)', border: '1px solid var(--warning)', background: 'hsla(35, 90%, 55%, 0.08)', borderRadius: 'var(--radius-md)', padding: 'var(--space-md)' }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontWeight: 600, fontSize: 'var(--font-size-sm)', color: 'var(--warning)', marginBottom: 6 }}>
                <AlertTriangle size={14} /> {t('content.deps_unresolved_heading')}
              </div>
              {unresolved.map((u, i) => (
                <div key={i} style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-secondary)' }}>
                  {t('content.deps_unresolved', { source: u.source_name || '—', name: u.project_name || u.project_id })}
                </div>
              ))}
            </div>
          )}
          <section className="content-compatibility-review" aria-live="polite" aria-label={t('content.install_compat_heading')}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-sm)', fontWeight: 600 }}>
              <AlertTriangle size={15} aria-hidden="true" /> {t('content.install_compat_heading')}
              {installCompatibilityBusy && <SnakeSpinner size={16} />}
            </div>
            {installCompatibilityBusy && <p>{t('content.install_compat_checking')}</p>}
            {installCompatibilityError && <p role="alert">{t('content.install_compat_error', { error: installCompatibilityError })}</p>}
            {installCompatibility && (() => {
              const findings = installCompatibility.report.findings;
              const confirmedCount = findings.filter((item) => item.status === 'confirmed').length;
              const potentialCount = findings.filter((item) => item.status === 'potential').length;
              const unknownCount = findings.filter((item) => item.status === 'unknown').length;
              return <>
                <p>{t('content.install_compat_summary', {
                  confirmed: String(confirmedCount), potential: String(potentialCount), unknown: String(unknownCount),
                })}</p>
                <details>
                  <summary>{t('content.install_compat_details', { count: String(findings.length) })}</summary>
                  {findings.length === 0 && installCompatibility.report.complete
                    ? <p>{t('content.install_compat_clean')}</p>
                    : findings.map((finding, index) => <article key={`${finding.code}-${index}`} className="content-compatibility-review__finding">
                      <strong>{t(`content.install_compat_${finding.status}`)}</strong>
                      <p>{finding.explanation}</p>
                      <small>{t('content.install_compat_context', {
                        files: finding.affectedFiles.join(', ') || '—',
                        ids: finding.affectedModIds.join(', ') || '—',
                      })}</small>
                      <details><summary>{t('content.install_compat_why')}</summary><p>{finding.basis}</p></details>
                    </article>)}
                  {!installCompatibility.report.complete && <p role="status">{t('content.install_compat_incomplete')}</p>}
                  {installCompatibility.report.candidateMetadataWarnings.length > 0 && (
                    <ul className="content-compatibility-review__metadata-warnings">
                      {installCompatibility.report.candidateMetadataWarnings.map((warning, index) => (
                        <li key={`${warning.candidateName}-${index}`}>
                          <strong>{warning.candidateName}:</strong>{' '}
                          {t(`content.install_compat_metadata_${warning.issue}`)}
                        </li>
                      ))}
                    </ul>
                  )}
                </details>
                {confirmedCount > 0 && <label style={{ display: 'flex', alignItems: 'flex-start', gap: 8, marginTop: 'var(--space-sm)' }}>
                  <input type="checkbox" checked={allowConfirmedConflicts} onChange={(event) => setAllowConfirmedConflicts(event.target.checked)} />
                  <span>{t('content.install_compat_override')}</span>
                </label>}
              </>;
            })()}
          </section>
          {direct.length > 0 && (
            <div style={{ marginBottom: 'var(--space-lg)' }}>
              <h3 style={{ fontSize: 'var(--font-size-md)', fontWeight: 600, marginBottom: 'var(--space-sm)' }}>{t('content.mods_heading', { label, count: direct.length.toString() })}</h3>
              {direct.map((item) => renderSelectedCard(item, false))}
            </div>
          )}
          {deps.length > 0 && (
            <div style={{ marginBottom: 'var(--space-lg)' }}>
              <h3 style={{ fontSize: 'var(--font-size-md)', fontWeight: 600, marginBottom: 'var(--space-sm)', color: 'var(--warning)' }}>{t('content.deps_heading', { count: deps.length.toString() })}</h3>
              {deps.map((item) => renderSelectedCard(item, true))}
            </div>
          )}
          {selectedItems.length === 0 && <div style={{ textAlign: 'center', padding: 'var(--space-2xl)', color: 'var(--text-tertiary)' }}>{t('common.no_items')}</div>}
        </div>
      </div>
      <Modal
        open={versionEditor !== null}
        onClose={() => setVersionEditor(null)}
        title={versionEditor
          ? t('content.change_version_title', { name: versionEditor.item.name })
          : ''}
        maxWidth={640}
        footer={
          <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
            <Button variant="ghost" onClick={() => setVersionEditor(null)}>{t('common.cancel')}</Button>
          </div>
        }
      >
        {versionEditor?.loading && (
          <div style={{ display: 'flex', justifyContent: 'center', padding: 'var(--space-xl)' }}>
            <SnakeSpinner size={24} />
          </div>
        )}
        {versionEditor?.error && (
          <div className="content-version-error" role="alert">
            {t('content.change_version_error', { error: versionEditor.error })}
          </div>
        )}
        {versionEditor && !versionEditor.loading && !versionEditor.error && (
          <>
            <div style={{ position: 'relative', marginBottom: 'var(--space-sm)' }}>
              <Search size={14} style={{ position: 'absolute', left: 10, top: '50%', transform: 'translateY(-50%)', color: 'var(--text-tertiary)', pointerEvents: 'none' }} />
              <input
                className="input"
                type="text"
                value={versionSearch}
                onChange={(event) => setVersionSearch(event.target.value)}
                placeholder={t('content.change_version_search')}
                aria-label={t('content.change_version_search')}
                autoFocus
                style={{ paddingLeft: 32 }}
              />
            </div>
            {recommendedVersions.length > 0 && (
              <div className="content-version-group">
                <div className="content-version-group__title">{t('content.change_version_recommended')}</div>
                {recommendedVersions.map(renderVersionOption)}
              </div>
            )}
            {otherVersions.length > 0 && (
              <div className="content-version-group">
                <div className="content-version-group__title">{t('content.change_version_other')}</div>
                {otherVersions.map(renderVersionOption)}
              </div>
            )}
            {recommendedVersions.length === 0 && otherVersions.length === 0 && (
              <div style={{ padding: 'var(--space-lg)', textAlign: 'center', color: 'var(--text-tertiary)' }}>
                {t('content.change_version_empty')}
              </div>
            )}
          </>
        )}
      </Modal>
      <Modal
        open={autoFix !== null}
        onClose={() => setAutoFix(null)}
        title={t('content.conflict_auto_title')}
        maxWidth={640}
        footer={
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 'var(--space-sm)' }}>
            <Button variant="ghost" onClick={() => setAutoFix(null)}>{t('common.cancel')}</Button>
            <Button
              onClick={applyAutoFix}
              disabled={!autoFix || autoFix.changes.length === 0}
            >
              {t('content.conflict_auto_apply')}
            </Button>
          </div>
        }
      >
        {autoFix && autoFix.changes.length > 0 && (
          <div className="content-autofix-list">
            {autoFix.changes.map((change) => (
              <div key={change.key} className="content-autofix-row">
                <div className="content-autofix-row__name">{change.targetName}</div>
                <div className="content-autofix-row__line">
                  {t('content.conflict_auto_current', { version: change.fromLabel })}
                </div>
                <div className="content-autofix-row__line content-autofix-row__line--next">
                  {t('content.conflict_auto_next', { version: change.toLabel })}
                </div>
                {change.reasons.map((reason, index) => (
                  <div key={`${change.key}-reason-${index}`} className="content-autofix-row__reason">
                    {t('content.conflict_auto_reason', {
                      source: reason.source_name,
                      requirement: reason.requirement,
                    })}
                  </div>
                ))}
              </div>
            ))}
          </div>
        )}
        {autoFix && autoFix.unresolved.length > 0 && (
          <div className="content-autofix-unresolved">
            <div className="content-autofix-unresolved__title">
              <AlertTriangle size={13} aria-hidden="true" />
              {t('content.conflict_auto_unresolved')}
            </div>
            {autoFix.unresolved.map((entry, index) => (
              <div key={`${conflictProjectKey(entry.conflict.provider, entry.conflict.project_id)}-${index}`} className="content-autofix-unresolved__row">
                <strong>{entry.conflict.project_name || entry.conflict.project_id}</strong>
                {' — '}
                {entry.code === 'incompatible' && t('content.conflict_auto_unresolved_incompatible')}
                {entry.code === 'ambiguous' && t('content.conflict_auto_unresolved_ambiguous')}
                {entry.code === 'no_candidate' && t('content.conflict_auto_unresolved_no_candidate')}
                {entry.code === 'dependency_managed' && t('content.conflict_auto_unresolved_dependency')}
                {entry.code === 'missing_versions' && t('content.conflict_auto_unresolved_missing')}
                {entry.code === 'not_selected' && t('content.conflict_auto_unresolved_not_selected')}
              </div>
            ))}
          </div>
        )}
      </Modal>
      </>
    );
  }

  // Search view
  return (
    <div style={{ flex: 1, display: 'flex', flexDirection: 'column', overflow: 'hidden' }}>
      {/* Header */}
      <div style={{ padding: 'var(--space-md) var(--space-xl)', borderBottom: '1px solid var(--surface-border)', display: 'flex', alignItems: 'center', gap: 'var(--space-md)', flexShrink: 0 }}>
        <Button variant="ghost" size="sm" onClick={requestLeave}><ArrowLeft size={16} /> {t('common.back')}</Button>
        <h2 style={{ margin: 0, fontSize: 'var(--font-size-lg)', fontWeight: 700, flex: 1 }}>{t('content.browse_heading', { label })}</h2>
      </div>

      {/* Search + sort bar */}
      <div style={{ padding: 'var(--space-sm) var(--space-xl)', borderBottom: '1px solid var(--surface-border)', display: 'flex', gap: 'var(--space-sm)', alignItems: 'center', flexShrink: 0, flexWrap: 'wrap' }}>
        {/* The field and Find are one unit: the field may shrink on a narrow
            window, the button never does. The selected counter is a separate
            sibling, so it cannot take width away from either of them. */}
        <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-sm)', flex: '1 1 320px', minWidth: 0 }}>
          <div style={{ position: 'relative', flex: 1, minWidth: 0 }}>
            <Search size={14} style={{ position: 'absolute', left: 10, top: '50%', transform: 'translateY(-50%)', color: 'var(--text-tertiary)', zIndex: 1, pointerEvents: 'none' }} />
            <input className="input" type="text" value={query} onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && handleSearch()}
              placeholder={SEARCH_PLACEHOLDERS[contentType]}
              aria-label={SEARCH_PLACEHOLDERS[contentType]}
              style={{ paddingLeft: 32, fontSize: 'var(--font-size-sm)' }} />
          </div>
          <Button size="sm" onClick={handleSearch} disabled={loading} loading={loading} style={{ flexShrink: 0 }}><Search size={14} /> {t('common.find')}</Button>
        </div>
        {/* Compact live count, right of Find. It wraps to its own line when
            the pane is too narrow instead of squeezing the search controls. */}
        {selectedItems.length > 0 && (
          <span
            role="status"
            style={{
              fontSize: 'var(--font-size-sm)',
              color: 'var(--text-secondary)',
              flexShrink: 0,
              whiteSpace: 'nowrap',
              fontVariantNumeric: 'tabular-nums',
            }}
          >
            {t('common.items_selected', { n: selectedItems.length.toString() })}
          </span>
        )}
        {/* Catalog provider switch: one browser for both catalogs. Same
            sliding-tab idiom as the terminal's log switcher (owner wave 25):
            the frame physically travels between the buttons. */}
        <SlidingTabs<ProviderId>
          tabs={[
            { id: 'modrinth', label: t('content.provider_modrinth') },
            { id: 'curseforge', label: t('content.provider_curseforge') },
          ]}
          active={providerId}
          onChange={changeProvider}
          ariaLabel={t('content.provider_label')}
          className="catalog-switch"
          style={{ flexShrink: 0, marginBottom: 0, borderBottom: 'none' }}
        />
      </div>

      {/* CurseForge without a configured key: search would just 401. */}
      {providerId === 'curseforge' && !curseforgeApiKey && (
        <div
          style={{
            margin: 'var(--space-xs) var(--space-xl) 0',
            border: '1px solid var(--warning)',
            background: 'hsla(35, 90%, 55%, 0.08)',
            borderRadius: 'var(--radius-md)',
            padding: '8px 12px',
            fontSize: 'var(--font-size-xs)',
            color: 'var(--warning)',
            flexShrink: 0,
          }}
        >
          {t('modpacks.curseforge_key_missing')}
        </div>
      )}

      {/* Sort controls — the same sliding frame as the provider switch */}
      <div style={{ display: 'flex', gap: 4, alignItems: 'center', padding: 'var(--space-xs) var(--space-xl)', flexShrink: 0 }}>
        <ArrowUpDown size={12} style={{ color: 'var(--text-tertiary)' }} />
        <SlidingTabs<SortMode>
          tabs={[
            { id: 'downloads', label: <><Star size={10} /> {t('content.sort_downloads')}</> },
            { id: 'newest', label: <><Calendar size={10} /> {t('content.sort_newest')}</> },
            { id: 'oldest', label: <><Calendar size={10} /> {t('content.sort_oldest')}</> },
          ]}
          active={sortMode}
          onChange={setSortMode}
          ariaLabel={t('content.sort_label')}
          className="catalog-switch"
          style={{ marginBottom: 0, borderBottom: 'none' }}
        />
      </div>

      {/* Split content */}
      <div style={{ display: 'flex', gap: 'var(--space-md)', flex: 1, overflow: 'hidden', padding: 'var(--space-sm) var(--space-xl)' }}>
        {/* Results list */}
        <div className="content-catalog" style={{ flex: selected ? '0 0 38%' : '1', overflowY: 'auto', display: 'flex', flexDirection: 'column', gap: 4 }}>
          {loading && <ResultListSkeleton variant="row" rows={5} />}
          {!loading && sortHits(displayHits).length === 0 && (
            <EmptyState compact icon={<Package size={24} />} title={t('content.empty_results', { label: label.toLowerCase() })} />
          )}
          {sortHits(displayHits).map((hit) => {
            const added = isAdded(hit.project_id, hit.slug, hit.title);
            const installed = isInstalled(hit.project_id, hit.slug, hit.title);
            return (
              <div key={hit.project_id}
                className={`content-list-row${selected?.project_id === hit.project_id ? ' content-list-row--selected' : ''}${added ? ' content-list-row--added' : ''}${installed ? ' content-list-row--installed' : ''}`}
                onClick={() => handleSelect(hit)}
                style={{
                  display: 'flex', gap: 'var(--space-sm)', padding: '8px 10px', cursor: 'pointer',
                  borderRadius: 'var(--radius-md)', border: '1px solid',
                  borderColor: selected?.project_id === hit.project_id ? 'var(--primary)' : added ? 'var(--success)' : installed ? 'hsla(150, 50%, 48%, 0.35)' : 'transparent',
                  transition: 'all 0.15s',
                }}
              >
                <RemoteIcon url={hit.icon_url} letter={hit.title.charAt(0)} size={36} radius={6} fontSize={14} />
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ fontWeight: 600, fontSize: 'var(--font-size-sm)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', display: 'flex', alignItems: 'center', gap: 6 }}>
                    {hit.title}
                    {(added || installed) && <Check size={12} color="var(--success)" />}
                  </div>
                  <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                    {hit.description}
                  </div>
                  <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-secondary)', marginTop: 2 }}>
                    {hit.downloads != null && t('content.download_count', { n: formatDownloads(hit.downloads) })}
                  </div>
                </div>
                <Button size="sm" variant={installed ? 'ghost' : added ? 'ghost' : 'primary'} onClick={(e) => { e.stopPropagation(); installed ? undefined : added ? removeByProjectId(hit.project_id) : addLatest(hit); }} disabled={installed || addingId === hit.project_id} loading={addingId === hit.project_id} style={{ flexShrink: 0, alignSelf: 'center', color: installed ? 'var(--text-tertiary)' : added ? 'var(--color-danger)' : undefined }}>
                  {installed ? <><Check size={12} /> {t('content.already_installed')}</> : added ? <X size={12} /> : <><Download size={12} /> {t('content.add_btn')}</>}
                </Button>
              </div>
            );
          })}
          <div ref={sentinelRef} style={{ height: 1 }} />
          {loadingMore && (
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'center', padding: 16, color: 'var(--text-tertiary)' }}>
              <SnakeSpinner size={18} />
            </div>
          )}
        </div>

        {/* Detail panel */}
        {selected && (
          <div className="content-detail-panel" style={{ flex: 1, overflowY: 'auto', padding: 'var(--space-md)' }}>
            {loadingDetail ? (
              <div style={{ display: 'flex', justifyContent: 'center', padding: 40 }}><SnakeSpinner size={24} /></div>
            ) : (
              <>
                <div style={{ display: 'flex', gap: 'var(--space-md)', marginBottom: 'var(--space-md)' }}>
                  <RemoteIcon url={selected.icon_url} letter={selected.title.charAt(0)} size={48} radius={8} fontSize={20} />
                  <div style={{ flex: 1 }}>
                    <h3 style={{ margin: 0, fontSize: 'var(--font-size-lg)', fontWeight: 700 }}>{selected.title}</h3>
                    <p style={{ margin: 0, fontSize: 'var(--font-size-sm)', color: 'var(--text-secondary)' }}>{selected.description}</p>
                    {selected.downloads != null && (
                      <p style={{ margin: '4px 0 0', fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)' }}>{t('content.download_count', { n: formatDownloads(selected.downloads) })}</p>
                    )}
                  </div>
                  <Button size="sm" variant={isInstalled(selected.project_id, selected.slug, selected.title) ? 'ghost' : isAdded(selected.project_id, selected.slug, selected.title) ? 'ghost' : 'primary'}
                    onClick={() => addLatest(selected)}
                    disabled={isInstalled(selected.project_id, selected.slug, selected.title) || isAdded(selected.project_id, selected.slug, selected.title) || addingId === selected.project_id}
                    loading={addingId === selected.project_id}
                    style={{ flexShrink: 0, alignSelf: 'flex-start' }}>
                    {isInstalled(selected.project_id, selected.slug, selected.title) ? <><Check size={12} /> {t('content.already_installed')}</> : isAdded(selected.project_id, selected.slug, selected.title) ? <><Check size={12} /> {t('content.added_btn')}</> : <><Download size={12} /> {t('content.add_btn')}</>}
                  </Button>
                  <button
                    type="button"
                    className="btn btn--ghost btn--sm"
                    aria-label={t('common.close')}
                    onClick={() => setSelected(null)}
                    style={{ padding: 2, height: 'auto', alignSelf: 'flex-start' }}
                  >
                    <X size={16} />
                  </button>
                </div>

                {/* Full description */}
                {modDetail?.body && (
                  <div ref={mdBodyRef} className="md-content" style={{ marginBottom: 'var(--space-md)', padding: 'var(--space-md)', background: 'var(--bg-tertiary)', borderRadius: 'var(--radius-md)' }}
                    dangerouslySetInnerHTML={{ __html: renderMarkdown(modDetail.body) }}
                    onClick={(e) => {
                      const a = (e.target as HTMLElement).closest('a');
                      if (a?.href?.startsWith('http')) { e.preventDefault(); openUrl(a.href); }
                    }} />
                )}
                {modDetail?.description && !modDetail.body && (
                  <div ref={modDetail.description ? mdBodyRef : undefined} className="md-content" style={{ marginBottom: 'var(--space-md)', padding: 'var(--space-md)', background: 'var(--bg-tertiary)', borderRadius: 'var(--radius-md)' }}
                    dangerouslySetInnerHTML={{ __html: renderMarkdown(modDetail.description) }}
                    onClick={(e) => {
                      const a = (e.target as HTMLElement).closest('a');
                      if (a?.href?.startsWith('http')) { e.preventDefault(); openUrl(a.href); }
                    }} />
                )}

                {/* Version selector */}
                {versions.length > 0 && (
                  <div style={{ marginBottom: 'var(--space-md)' }}>
                    <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: 'var(--space-sm)' }}>
                      <span style={{ fontSize: 'var(--font-size-sm)', fontWeight: 600 }}>{t('content.versions_label')}</span>
                      <span style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)' }}>{t('content.versions_available', { n: versions.length.toString() })}</span>
                    </div>
                    <div style={{ maxHeight: 240, overflowY: 'auto', borderRadius: 'var(--radius-md)', border: '1px solid var(--surface-border)' }}>
                      {versions.slice(0, versionLimit).map((v: any) => {
                        const file = v.files?.find((f: any) => f.primary) || v.files?.[0];
                        const alreadyAdded = selectedItems.some((m) => m.filename === file?.filename);
                        const addVersion = () => {
                          if (alreadyAdded || !file) return;
                          const item: SelectedItem = {
                            name: selected.title, iconUrl: selected.icon_url ?? undefined,
                            downloadUrl: file.url, filename: file.filename,
                            source: providerId, projectId: selected.project_id,
                            versionId: v.id,
                            versionName: v.name || v.version_number,
                            sha1: file.hashes?.sha1,
                            fileId: file.file_id,
                            size: file.size,
                          };
                          const next = pinSameProjectVersion(selectedItemsRef.current, item);
                          commitSelectedItems(next);
                          // A pinned version goes through the same backend
                          // resolution as "add latest" (item 14).
                          applyResolution(next);
                        };
                        return (
                          <div
                            key={v.id}
                            className="content-version-row"
                            role="button"
                            tabIndex={alreadyAdded || !file ? -1 : 0}
                            aria-disabled={alreadyAdded || !file}
                            onClick={addVersion}
                            onKeyDown={(e) => {
                              if (e.key !== 'Enter' && e.key !== ' ') return;
                              e.preventDefault();
                              addVersion();
                            }}
                            style={{
                              display: 'flex', alignItems: 'center', justifyContent: 'space-between',
                              padding: '8px 12px', cursor: alreadyAdded || !file ? 'default' : 'pointer', fontSize: 'var(--font-size-sm)',
                              background: alreadyAdded ? 'hsla(150, 60%, 50%, 0.08)' : 'transparent',
                              borderBottom: '1px solid var(--surface-border)',
                            }}>
                            <div style={{ flex: 1, overflow: 'hidden' }}>
                              <div style={{ fontWeight: 500 }}>{v.name || v.version_number}</div>
                              <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)' }}>
                                {v.game_versions && v.game_versions.length > 0 && <span>{v.game_versions.join(', ')} · </span>}
                                {v.date_published && new Date(v.date_published).toLocaleDateString()}
                              </div>
                            </div>
                            {alreadyAdded ? <Check size={12} color="var(--success)" /> : <span style={{ fontSize: 'var(--font-size-xs)', color: 'var(--primary)' }}>{t('content.add_btn')}</span>}
                          </div>
                        );
                      })}
                      {versionLimit < versions.length && (
                        <div ref={versionSentinelRef} style={{ height: 1 }} />
                      )}
                    </div>
                  </div>
                )}
              </>
            )}
          </div>
        )}
      </div>

      {/* Bottom bar with selected chips + Confirm */}
      {selectedItems.length > 0 && (
        <div className="selection-bar" style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-sm)', padding: 'var(--space-sm) var(--space-md)', flexShrink: 0, margin: '0 var(--space-xl) var(--space-md)' }}>
          <div style={{ flex: 1, display: 'flex', gap: 4, overflowX: 'auto' }}>
            {selectedItems.map((m, i) => (
              <div key={i} style={{ display: 'flex', alignItems: 'center', gap: 4, padding: '2px 8px', borderRadius: 999, background: m.isDependency ? 'var(--warning-dim)' : 'var(--primary-dim)', fontSize: 11, whiteSpace: 'nowrap', flexShrink: 0 }}>
                {m.name}
                <button
                  type="button"
                  className="selection-chip__remove"
                  aria-label={t('content.remove_item', { name: m.name })}
                  onClick={() => removeItem(i)}
                >
                  <X size={10} />
                </button>
              </div>
            ))}
          </div>
          <Button size="sm" variant="ghost" onClick={() => setSelectedItems([])} style={{ flexShrink: 0 }}>{t('common.clear')}</Button>
          <Button size="sm" onClick={() => { void openInstallConfirmation(); }} disabled={resolving || selectedItems.length === 0} style={{ flexShrink: 0 }}>
            {t('common.confirm')}
          </Button>
        </div>
      )}

      {/* Leave confirmation: back button would discard the selection.
          Shared confirm modal, portaled to the body so it is not clipped by
          the browser pane's own scroll containers. */}
      {createPortal(
        <ConfirmDialog
          open={showLeaveConfirm}
          title={t('content.leave_confirm_title')}
          description={t('content.leave_confirm_text', { count: selectedItems.length.toString() })}
          onConfirm={() => {
            setShowLeaveConfirm(false);
            onClose();
          }}
          onCancel={() => setShowLeaveConfirm(false)}
          confirmLabel={t('common.leave')}
          variant="primary"
        />,
        document.body
      )}
    </div>
  );
}
