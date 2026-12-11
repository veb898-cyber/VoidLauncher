import { useState, useEffect, useCallback, useRef, useMemo, memo } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import { openUrl } from '@tauri-apps/plugin-opener';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Package, FolderOpen, Download, Search, Check, Trash2, ArrowRight, AlertTriangle, X, ChevronUp, ChevronDown, List, Info } from 'lucide-react';
import { Button } from '../ui/Button';
import { ConfirmDialog } from '../ui/ConfirmDialog';
import { Modal } from '../ui/Modal';
import { RefreshIcon } from '../ui/RefreshIcon';
import { Tooltip } from '../ui/Tooltip';
import { addToast } from '../ui/Toast';
import { logUiMessage } from '../../lib/uiLog';
import { ContentBrowser, type ContentType } from './ContentBrowser';
import { ModListExportDialog } from './ModListExportDialog';
import { UpdateCompatibilityReview } from './UpdateCompatibilityReview';
import { validateInstallCompatibility, type InstallCompatibility } from '../../lib/installCompatibilityContract';
import {
  buildUpdateReviewRequest,
  canApplyReviewedUpdates,
  updateReviewNotice,
  updateSelectionSignature,
} from '../../lib/updateCompatibility';
import { useFocusStore } from '../../stores/focusStore';
import { useEventStore } from '../../hooks/useGameEvents';
import { isInstanceRunning } from '../../lib/runningGames';
import { useT } from '../../lib/i18n';
import { useIconCacheStore } from '../../stores/iconCacheStore';
import { useThemeStore } from '../../stores/themeStore';
import { useContentViewStore } from '../../stores/contentViewStore';
import {
  EMPTY_UPDATE_CHECK,
  updateCheckFiles,
  useUpdateCheckStore,
  type UpdateInfo,
} from '../../stores/updateCheckStore';
import { RemoteIcon } from '../../lib/remoteImage';
import type { CompatState } from '../../lib/contentProviders';
import { DeferredContentRefresh } from '../../lib/deferredContentRefresh';
import { moveActiveContent, resourcePacksOptionsOrder } from '../../lib/contentOrder';
import {
  modLoadersLabel,
  modVersionLabel,
  normalizeModLoaders,
} from '../../lib/modDisplay';
import {
  importPromptForResult,
  importStatusMessage,
  isLocalImportFailure,
  localImportErrorKey,
  localImportReloadHintKey,
  type LocalImportPrompt,
  type LocalImportResult,
} from '../../lib/localImport';

/**
 * Builds tab feedback is intentionally snappier than the shared 600 ms: list
 * refreshes and update checks in this tab are often near-instant, so the
 * spinner should not linger after the result is already on screen. Long
 * operations still spin until they actually finish (the hook only keeps the
 * icon class on; it never delays the operation).
 */
const BUILDS_REFRESH_MIN_SPIN_MS = 300;

/// Strip a trailing version like "_v1.2.3", "-1.0", " v3.2" from a name
function strip_version_suffix(name: string): string {
  return name
    .replace(/[_\-\s]v?\d+(\.\d+)*[a-z]?$/i, '')
    .replace(/[_\-\s]\d+\.\d+\.\d+$/i, '')
    .trim();
}

/// Build a list of progressively-shorter name variants to try in a Modrinth search
function build_name_variants(name: string): string[] {
  const variants: string[] = [];
  if (!name) return variants;
  variants.push(name);
  const stripped = strip_version_suffix(name);
  if (stripped && stripped !== name) variants.push(stripped);
  // First 1-2 words as last-resort
  const words = stripped.split(/[\s_\-()]+/).filter(Boolean);
  if (words.length >= 2) variants.push(words.slice(0, 2).join(' '));
  if (words.length >= 1) variants.push(words[0]);
  return variants;
}

/// Run `fn` over `items` with at most `limit` concurrent invocations.
/// Unlike fixed-size batches, one slow item (e.g. a network fallback with
/// retries) only occupies its own slot instead of stalling everyone else's.
async function runPool<T>(items: T[], limit: number, fn: (item: T) => Promise<void>): Promise<void> {
  let idx = 0;
  const workers: Promise<void>[] = [];
  const n = Math.max(1, Math.min(limit, items.length));
  for (let w = 0; w < n; w++) {
    workers.push((async () => {
      while (idx < items.length) {
        const item = items[idx++];
        try { await fn(item); } catch { }
      }
    })());
  }
  await Promise.all(workers);
}

interface ContentItem {
  filename: string;
  name: string;
  description?: string;
  version: string;
  version_known?: boolean;
  provider: string;
  loaders?: string[];
  enabled: boolean;
  icon: string | null;
  size?: number;
  slug?: string | null;
  slug_verified?: boolean;
  project_id?: string;
  /** Jar-declared internal mod id (independent of the provider project id). */
  mod_id?: string;
  /** Jar-declared authors, used by the mod list export. */
  authors?: string[];
  /** Jar-declared homepage; a fallback when there is no provider project id. */
  homepage?: string;
}

interface ContentProvenance {
  filename: string;
  content_type: string;
  provider: string;
  project_id: string | null;
  version_id: string | null;
  file_id: string | null;
  project_name: string | null;
  version_number: string | null;
  source_url: string | null;
  file_exists: boolean;
  recorded_hash: string | null;
  actual_hash: string | null;
  integrity: 'verified' | 'mismatch' | 'not_recorded' | 'file_missing' | 'error';
  publisher: 'not_verified' | 'local' | 'unknown';
  content_safety: 'unknown';
  notes: string[];
}

/** Match the backend's name ordering for disabled entries. */
function compareContentNames(a: ContentItem, b: ContentItem): number {
  return a.name < b.name ? -1 : a.name > b.name ? 1 : 0;
}

interface UpdateReviewState {
  updates: UpdateInfo[];
  scope: 'single' | 'all';
  signature: string;
  compatibility: InstallCompatibility | null;
  busy: boolean;
  error: string | null;
}

let updateRequestSeq = 0;
function nextUpdateRequestId(): string {
  updateRequestSeq += 1;
  return `upd-${Date.now().toString(36)}-${updateRequestSeq}`;
}

/**
 * Session cache of the last list per `instance:subfolder`. The tabs are
 * keyed in InstanceDetail, so switching a tab (or an instance) remounts the
 * manager; without this cache every return painted the skeleton again even
 * though the files had just been read. The list is shown from here
 * immediately and refreshed in place, exactly like the icon cache.
 */
const contentListCache = new Map<string, ContentItem[]>();

interface Props {
  instanceName: string;
  contentType: ContentType;
  mcVersion?: string | null;
  loader?: string | null;
  onOpenFolder: () => void;
}

const SUBFOLDER: Record<ContentType, string> = {
  mod: 'mods',
  resourcepack: 'resourcepacks',
  shader: 'shaderpacks',
};

interface ContentRowProps {
  item: ContentItem;
  idx: number;
  isSelected: boolean;
  iconsResolving: boolean;
  /** Normalized compatibility state; only `incompatible`/`unverified` show a badge. */
  compatState?: CompatState;
  compatTarget: string;
  onRowClick: (filename: string, e: { ctrlKey: boolean; metaKey: boolean }) => void;
  onContext: (e: React.MouseEvent, filename: string) => void;
  onToggle: (item: ContentItem) => void;
}

/**
 * Row-local icon selection from the session cache.
 *
 * Each row subscribes to the cache itself and selects only its own key, so an
 * icon arriving re-renders just that row. Selecting the whole cache in the
 * manager re-rendered the manager and reconciled every row once per icon
 * (hundreds of times while a large instance warms up).
 */
function useContentItemIcon(item: ContentItem): string | null {
  return useIconCacheStore((s) => {
    if (item.icon && item.icon.startsWith('data:')) return item.icon;
    if (item.project_id) {
      const hit =
        s.cache.get(`modrinth:${item.project_id}`) ||
        s.cache.get(`curseforge:${item.project_id}`);
      if (hit) return hit;
    }
    const hit = s.cache.get(`file:${item.filename}`);
    if (hit) return hit;
    // Remote CDN icon: hand the URL to RemoteIcon; useRemoteImage fetches it
    // through cmd_fetch_icon_url and shows a shine until it settles.
    if (item.icon && !item.icon.startsWith('data:') && item.icon.includes('/')) {
      return item.icon;
    }
    return null;
  });
}

/// Compatibility mark shared by the table row and the card row: only
/// `incompatible`/`unverified` render, with the explanatory tooltip.
function CompatBadge({ state, target }: { state?: CompatState; target: string }) {
  const t = useT();
  if (state === 'incompatible') {
    return (
      <Tooltip content={t('content.compat_incompatible', { target })}>
        <div style={{ position: 'relative', display: 'inline-flex', cursor: 'help' }}>
          <div style={{ width: 20, height: 20, borderRadius: '50%', border: '2px solid var(--color-danger)', display: 'flex', alignItems: 'center', justifyContent: 'center', color: 'var(--color-danger)' }}>
            <X size={12} />
          </div>
        </div>
      </Tooltip>
    );
  }
  if (state === 'unverified') {
    return (
      <Tooltip content={t('content.compat_unverified', { target })}>
        <div style={{ position: 'relative', display: 'inline-flex', cursor: 'help' }}>
          <div style={{ width: 20, height: 20, borderRadius: '50%', border: '2px solid var(--warning)', display: 'flex', alignItems: 'center', justifyContent: 'center', color: 'var(--warning)' }}>
            <AlertTriangle size={12} />
          </div>
        </div>
      </Tooltip>
    );
  }
  return null;
}

/// Memoized table row. With ~250 mods, re-rendering the whole table on every
/// parent state change (selection, search, icon cache updates) caused visible
/// UI jank; with memo only the actually-changed rows re-render.
export const ContentRow = memo(function ContentRow({
  item, idx, isSelected, iconsResolving, compatState,
  compatTarget,
  onRowClick, onContext, onToggle,
}: ContentRowProps) {
  const t = useT();
  const iconSrc = useContentItemIcon(item);
  const versionLabel = modVersionLabel(item.version, item.version_known, t('manager.version_unknown'));
  const loadersLabel = modLoadersLabel(item.loaders);
  return (
    <div
      className={`content-list-row content-list-row--table${idx % 2 === 1 ? ' content-list-row--alt' : ''}${isSelected ? ' content-list-row--selected' : ''}`}
      onContextMenu={(e) => { e.preventDefault(); onContext(e, item.filename); }}
      style={{
        display: 'grid', gridTemplateColumns: '28px 36px 1fr 1fr 80px 28px',
        padding: '4px var(--space-2xl)', alignItems: 'center',
        borderBottom: '1px solid var(--surface-border)',
        opacity: item.enabled ? 1 : 0.45,
        transition: 'background 0.12s',
        minHeight: 36,
      }}
    >
      <div style={{ display: 'flex', justifyContent: 'center' }}>
        <button
          type="button"
          role="checkbox"
          aria-checked={item.enabled}
          aria-label={`${item.enabled ? t('common.disable') : t('common.enable')}: ${item.name}`}
          className="content-list-toggle"
          onClick={() => onToggle(item)}
          style={{ width: 16, height: 16, padding: 0, borderRadius: 3, cursor: 'pointer', border: '1.5px solid ' + (!item.enabled ? 'var(--text-tertiary)' : 'var(--primary)'), background: !item.enabled ? 'transparent' : 'var(--primary)', display: 'flex', alignItems: 'center', justifyContent: 'center', transition: 'all 0.15s' }}>
          {item.enabled && <Check size={10} color="white" strokeWidth={3} />}
        </button>
      </div>
      <button
        type="button"
        className="content-list-row-select"
        aria-pressed={isSelected}
        aria-label={item.name}
        onClick={(e) => onRowClick(item.filename, e)}
        style={{
          gridColumn: '2 / -1',
          display: 'grid',
          gridTemplateColumns: '36px 1fr 1fr 80px 28px',
          alignItems: 'center',
          padding: 0,
          border: 0,
          background: 'transparent',
          color: 'inherit',
          textAlign: 'left',
          cursor: 'pointer',
          minWidth: 0,
        }}
      >
        <div style={{ display: 'flex', justifyContent: 'center' }}>
          <RemoteIcon
            url={iconSrc}
            letter={item.name.charAt(0)}
            size={28}
            radius={4}
            fontSize={10}
            pending={iconsResolving && !iconSrc}
          />
        </div>
        <div style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', fontSize: 'var(--font-size-sm)', fontWeight: 500, paddingRight: 8 }}>
          {item.name}
        </div>
        <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-secondary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
          {versionLabel}
          {loadersLabel ? <span style={{ color: 'var(--text-tertiary)' }}> · {loadersLabel}</span> : null}
        </div>
        <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)' }}>
          {item.provider || ''}
        </div>
        <div>
          <CompatBadge state={compatState} target={compatTarget} />
        </div>
      </button>
    </div>
  );
});

/// Card form of a list entry — the owner's «новый интерфейс» for the mods /
/// resource packs / shaders sections (settings toggle, default on): one card
/// per entry instead of a table row. The row inside the card keeps the old
/// table reading — name left, version in the middle, source right — on a
/// single tall line (icon height rules the card), and the gaps between cards
/// stay at 4px so even long lists don't stretch too far.
export const ContentCardRow = memo(function ContentCardRow({
  item, isSelected, iconsResolving, compatState,
  compatTarget,
  onRowClick, onContext, onToggle,
}: Omit<ContentRowProps, 'idx'>) {
  const t = useT();
  const iconSrc = useContentItemIcon(item);
  const versionLabel = modVersionLabel(item.version, item.version_known, t('manager.version_unknown'));
  const loadersLabel = modLoadersLabel(item.loaders);
  return (
    <div
      className={`glass-card content-list-card${isSelected ? ' glass-card--selected' : ''}`}
      onContextMenu={(e) => { e.preventDefault(); onContext(e, item.filename); }}
      style={{
        display: 'flex', alignItems: 'center', gap: 'var(--space-sm)',
        padding: '8px var(--space-lg)',
        opacity: item.enabled ? 1 : 0.45,
        transition: 'background 0.12s',
      }}
    >
      <button
        type="button"
        role="checkbox"
        aria-checked={item.enabled}
        aria-label={`${item.enabled ? t('common.disable') : t('common.enable')}: ${item.name}`}
        className="content-list-toggle"
        onClick={() => onToggle(item)}
        style={{ width: 16, height: 16, padding: 0, borderRadius: 3, cursor: 'pointer', border: '1.5px solid ' + (!item.enabled ? 'var(--text-tertiary)' : 'var(--primary)'), background: !item.enabled ? 'transparent' : 'var(--primary)', display: 'flex', alignItems: 'center', justifyContent: 'center', transition: 'all 0.15s', flexShrink: 0 }}>
        {item.enabled && <Check size={10} color="white" strokeWidth={3} />}
      </button>
      <button
        type="button"
        className="content-list-card-select"
        aria-pressed={isSelected}
        aria-label={item.name}
        onClick={(e) => onRowClick(item.filename, e)}
        style={{
          flex: 1,
          minWidth: 0,
          display: 'flex',
          alignItems: 'center',
          gap: 'var(--space-sm)',
          padding: 0,
          border: 0,
          background: 'transparent',
          color: 'inherit',
          textAlign: 'left',
          cursor: 'pointer',
        }}
      >
        <div style={{ display: 'flex', flexShrink: 0 }}>
          <RemoteIcon
            url={iconSrc}
            letter={item.name.charAt(0)}
            size={28}
            radius={4}
            fontSize={10}
            pending={iconsResolving && !iconSrc}
          />
        </div>
        <div style={{ flex: 1, minWidth: 0, display: 'grid', gridTemplateColumns: '1fr 1fr 80px', gap: 'var(--space-sm)', alignItems: 'center' }}>
          <div style={{ minWidth: 0 }}>
            <div style={{ fontSize: 'var(--font-size-sm)', fontWeight: 500, paddingRight: 8, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {item.name}
            </div>
            {item.description ? (
              <div style={{ fontSize: '11px', color: 'var(--text-tertiary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {item.description}
              </div>
            ) : null}
          </div>
          <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-secondary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
            {versionLabel}
            {loadersLabel ? <span style={{ color: 'var(--text-tertiary)' }}> · {loadersLabel}</span> : null}
          </div>
          <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
            {item.provider || ''}
          </div>
        </div>
        {compatState && (
          <div style={{ flexShrink: 0 }}>
            <CompatBadge state={compatState} target={compatTarget} />
          </div>
        )}
      </button>
    </div>
  );
});

function ContentManagerImpl({ instanceName, contentType, mcVersion, loader, onOpenFolder }: Props) {
  const t = useT();
  const contentKey = `${instanceName}:${SUBFOLDER[contentType]}`;
  const cachedList = contentListCache.get(contentKey);
  const [items, setItems] = useState<ContentItem[]>(() => cachedList ?? []);
  const [loading, setLoading] = useState(true);
  // A cached list (even an empty one) means the pane has real content to
  // show at once: refresh in the background, never flash the skeleton.
  const [hasLoaded, setHasLoaded] = useState(() => cachedList !== undefined);
  const [skeletonVisible, setSkeletonVisible] = useState(false);
  const [iconsResolving, setIconsResolving] = useState(false);
  const [reordering, setReordering] = useState(false);
  const reorderingRef = useRef(false);
  const [search, setSearch] = useState('');
  // Selected by filename (NOT by filtered index) so changing the search
  // query doesn't shift the selection onto the wrong items. `Set<string>`
  // is also stable across `items` array reorders from re-loads.
  const [selectedFilenames, setSelectedFilenames] = useState<Set<string>>(new Set());
  const [provenanceOpen, setProvenanceOpen] = useState(false);
  const [provenance, setProvenance] = useState<ContentProvenance | null>(null);
  const [provenanceAuthors, setProvenanceAuthors] = useState<string[]>([]);
  const [provenanceLoading, setProvenanceLoading] = useState(false);
  const [provenanceError, setProvenanceError] = useState<string | null>(null);
  const [removeTargets, setRemoveTargets] = useState<string[] | null>(null);
  const [removing, setRemoving] = useState(false);
  const [contextMenu, setContextMenu] = useState<{ x: number; y: number; filename: string } | null>(null);
  const [compatibility, setCompatibility] = useState<Record<string, CompatState>>({});
  const deferredContentRefresh = useRef(new DeferredContentRefresh());
  const updateCheckKey = `${instanceName}:${SUBFOLDER[contentType]}`;
  const updateCheck = useUpdateCheckStore((s) => s.checks[updateCheckKey]) ?? EMPTY_UPDATE_CHECK;
  const startUpdateCheck = useUpdateCheckStore((s) => s.start);
  const succeedUpdateCheck = useUpdateCheckStore((s) => s.succeed);
  const failUpdateCheck = useUpdateCheckStore((s) => s.fail);
  const removeUpdate = useUpdateCheckStore((s) => s.remove);
  const dismissUpdateCheck = useUpdateCheckStore((s) => s.dismiss);
  const checkingUpdates = updateCheck.running;
  const updates = updateCheck.updates;
  const [showBrowser, setShowBrowser] = useState(false);
  const [showExport, setShowExport] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const [importPrompts, setImportPrompts] = useState<LocalImportPrompt[]>([]);
  const [importBusy, setImportBusy] = useState(false);
  const currentImportPrompt = importPrompts[0] ?? null;
  const conflictPrompt = currentImportPrompt?.kind === 'conflict' ? currentImportPrompt : null;
  const duplicatePrompt = currentImportPrompt?.kind === 'duplicate' ? currentImportPrompt : null;
  const activationPrompt = currentImportPrompt?.kind === 'activation' ? currentImportPrompt : null;
  const [downloadingMods, setDownloadingMods] = useState<Set<string>>(new Set());
  const [updateProgress, setUpdateProgress] = useState<{ current: number; total: number } | null>(null);
  const [confirmCloseUpdates, setConfirmCloseUpdates] = useState(false);
  const [stoppingUpdates, setStoppingUpdates] = useState(false);
  const abortUpdatesRef = useRef(false);
  const [updateReview, setUpdateReview] = useState<UpdateReviewState | null>(null);
  const [allowUpdateConflicts, setAllowUpdateConflicts] = useState(false);
  const [applyingUpdates, setApplyingUpdates] = useState(false);
  const updateReviewReqRef = useRef(0);
  // Heavy effects (file watcher, compatibility checks) are skipped while the window
  // is unfocused AND a game is running — this is the "frozen" state. State and UI
  // remain mounted; only the network/CPU work is suspended.
  const isFrozen = useFocusStore((s) => s.isFrozen);
  // Per-instance, not a global "some game is running" flag: a warning for a
  // resource pack imported into instance B must not appear because instance A
  // happens to be running.
  const runningGameIds = useEventStore((s) => s.runningGameIds);
  const isGameRunning = isInstanceRunning(runningGameIds, instanceName);

  // Card list mode: Liquid Glass material + the settings toggle (default on).
  // Normal themes keep the table, so the flag alone never switches the view.
  const cardsView = useThemeStore((s) => s.liquidGlass) && useContentViewStore((s) => s.cards);

  // Session icon cache: read through stable store methods only. Subscribing to
  // the whole store here re-rendered the manager (and reconciled every row)
  // once per resolved icon - hundreds of times while a large mod list warms
  // up. Rows subscribe to their own icon key instead; the parent never does.
  const setIcon = useIconCacheStore((s) => s.setIcon);
  const getIcon = useIconCacheStore((s) => s.getIcon);
  const projectNameCache = useRef<Map<string, string>>(new Map());
  const loadGen = useRef(0);

  const TYPE_LABELS: Record<ContentType, string> = {
    mod: t('content.type_mod'),
    resourcepack: t('content.type_resourcepack'),
    shader: t('content.type_shader'),
  };

  // Field-level placeholders say what THIS section searches (owner pass:
  // a bare "Поиск" does not tell mods from shaders).
  const SEARCH_PLACEHOLDERS: Record<ContentType, string> = {
    mod: t('content.search_placeholder_mod'),
    resourcepack: t('content.search_placeholder_resourcepack'),
    shader: t('content.search_placeholder_shader'),
  };

  const label = TYPE_LABELS[contentType];
  const subfolder = SUBFOLDER[contentType];

  const cacheIcon = useCallback((key: string, value: string) => {
    if (!key) return;
    if (getIcon(key) === value) return;
    // Memory-only session store; nothing is written to disk.
    setIcon(key, value);
  }, [getIcon, setIcon]);

  const fetchPackIcons = useCallback(async (rawPacks: any[]) => {
    // Use the same source as PackBrowser: Modrinth CDN icons. For packs with project_id,
    // do a direct lookup. For others, search Modrinth by name to find the project.
    // Local pack.png is a fallback if Modrinth icon is missing.
    const projectType = contentType === 'resourcepack' ? 'resourcepack' : contentType === 'shader' ? 'shader' : 'mod';
    const cache = useIconCacheStore.getState().cache;

    // Build per-pack plans: track which keys are settled and which need a fetch.
    type Plan = { filename: string; name: string; projectId: string | null; modrinthKey: string; localKey: string; hasModrinth: boolean; hasLocal: boolean; resolved: boolean; isCf: boolean };
    const plans = new Map<string, Plan>();
    for (const p of rawPacks) {
      if (!p.filename) continue;
      let projectId: string | null = p.project_id || null;
      if (!projectId) {
        projectId = projectNameCache.current.get(p.name) || null;
      }
      const isCf = (p.provider || '').toLowerCase() === 'curseforge';
      const modrinthKey = projectId ? (isCf ? `curseforge:${projectId}` : `modrinth:${projectId}`) : '';
      const localKey = `file:${p.filename}`;
      const hasModrinth = !!modrinthKey && cache.has(modrinthKey);
      const hasLocal = cache.has(localKey);
      plans.set(p.filename, { filename: p.filename, name: p.name, projectId, modrinthKey, localKey, hasModrinth, hasLocal, resolved: false, isCf });
    }

    // Step 1: apply cached icons immediately
    for (const plan of plans.values()) {
      if (plan.hasModrinth && plan.modrinthKey) cacheIcon(plan.modrinthKey, cache.get(plan.modrinthKey)!);
      if (plan.hasLocal) cacheIcon(plan.localKey, cache.get(plan.localKey)!);
      if (plan.hasModrinth || plan.hasLocal) plan.resolved = true;
    }

    // Step 2: fetch the local pack.png for every pack that still needs an
    // icon (resource packs almost always ship one). Doing this BEFORE the
    // network search guarantees that locally-shipped packs (Better MC
    // overrides, datapacks, etc.) always get their real icon.
    const needLocal = Array.from(plans.values()).filter((p) => !p.hasModrinth && !p.hasLocal);
    await runPool(needLocal, 8, async (plan) => {
      try {
        const icon = await invoke<string | null>('cmd_get_pack_icon', { instanceName, packType: subfolder, filename: plan.filename });
        if (icon) {
          plan.hasLocal = true;
          plan.resolved = true;
          cacheIcon(plan.localKey, icon);
        }
      } catch { }
    });

    // Step 3: for packs still lacking an icon and a project_id, search
    // Modrinth by name. Packs that got a local icon are skipped.
    const needSearch = Array.from(plans.values()).filter((p) => !p.projectId && !p.resolved && !p.hasLocal);
    await runPool(needSearch, 4, async (plan) => {
      if (!plan.name) return;
      const variants = build_name_variants(plan.name);
      for (const query of variants) {
        try {
          const res = await invoke<{ hits: Array<{ project_id: string; title?: string; icon_url: string | null }> }>('cmd_search_modrinth', {
            query, projectType, mcVersion: null, loader: null, offset: 0, limit: 5,
          });
          const lower = plan.name.toLowerCase();
          const hit = res.hits.find((h) => h.title?.toLowerCase() === lower)
                   || res.hits.find((h) => h.title?.toLowerCase().startsWith(lower.split(' ')[0]))
                   || res.hits[0];
          if (hit?.project_id) {
            plan.projectId = hit.project_id;
            plan.modrinthKey = `modrinth:${hit.project_id}`;
            projectNameCache.current.set(plan.name, hit.project_id);
            if (cache.has(plan.modrinthKey)) {
              plan.hasModrinth = true;
              plan.resolved = true;
              cacheIcon(plan.modrinthKey, cache.get(plan.modrinthKey)!);
            }
            return;
          }
        } catch { }
      }
    });

    // Step 4: fetch project info for plans that need it — CurseForge detail
    // (logo) for CF packs, Modrinth project for the rest.
    const needModrinthFetch = Array.from(plans.values()).filter((p) => p.projectId && p.modrinthKey && !p.hasModrinth && !p.resolved);
    await runPool(needModrinthFetch, 6, async (plan) => {
      try {
        if (plan.isCf) {
          const resp = await invoke<{ logo?: { thumbnailUrl?: string | null; url?: string | null } | null }>('cmd_get_curseforge_mod_detail', { modId: Number(plan.projectId) });
          const icon = resp?.logo?.thumbnailUrl || resp?.logo?.url;
          if (icon) {
            plan.hasModrinth = true;
            plan.resolved = true;
            cacheIcon(plan.modrinthKey, icon);
          }
          return;
        }
        const project = await invoke<{ icon_url?: string | null }>('cmd_get_modrinth_project', { id: plan.projectId! });
        if (project?.icon_url) {
          plan.hasModrinth = true;
          plan.resolved = true;
          cacheIcon(plan.modrinthKey, project.icon_url);
        }
      } catch { }
    });
  }, [instanceName, subfolder, contentType, cacheIcon]);

  const loadItems = useCallback(async () => {
    deferredContentRefresh.current.clear();
    const gen = ++loadGen.current;
    setLoading(true);
    setIconsResolving(true);
    try {
      if (contentType === 'mod') {
        const raw = await invoke<any[]>('cmd_get_mod_metadata', { instanceName });
        if (gen !== loadGen.current) return;
        const mapped = raw.map((m) => ({
          filename: m.filename,
          name: m.name,
          version: m.version || '',
          version_known: typeof m.version_known === 'boolean' ? m.version_known : Boolean(m.version),
          provider: !m.provider || m.provider === 'Local' ? t('manager.provider_local') : m.provider,
          loaders: Array.isArray(m.loaders) ? m.loaders : [],
          enabled: m.enabled,
          icon: m.icon,
          slug: m.slug,
          slug_verified: m.slug_verified,
          project_id: typeof m.project_id === 'string'
            ? m.project_id
            : (m.slug_verified ? m.slug : undefined),
          mod_id: typeof m.mod_id === 'string' ? m.mod_id : undefined,
          authors: Array.isArray(m.authors) ? m.authors : [],
          homepage: typeof m.homepage === 'string' ? m.homepage : undefined,
        }));
        setItems(mapped);
        setHasLoaded(true);
        setLoading(false);

        // Jar metadata gives an instant fallback name; replace it with the
        // canonical provider title once the background lookup finishes.
        void (async () => {
          try {
            const names = await invoke<Record<string, string>>('cmd_resolve_mod_project_names', { instanceName });
            if (gen !== loadGen.current || !names) return;
            setItems((prev) => prev.map((item) => (
              names[item.filename] && names[item.filename] !== item.name
                ? { ...item, name: names[item.filename] }
                : item
            )));
          } catch { }
        })();

        const cache = useIconCacheStore.getState().cache;
        const uncached = raw.filter((m) => {
          if (m.icon && m.icon.startsWith('data:')) return false;
          return !cache.get(`file:${m.filename}`);
        });

        if (uncached.length === 0) {
          if (gen === loadGen.current) setIconsResolving(false);
          return;
        }

        // Sliding-window pool: a slow item (network fallback with retries)
        // only occupies its own slot instead of stalling the next batch.
        try {
          await runPool(uncached, 10, async (m) => {
            if (gen !== loadGen.current) return;
            const key = `file:${m.filename}`;
            try {
              const icon = await invoke<string | null>('cmd_get_mod_icon', { instanceName, filename: m.filename });
              if (icon && gen === loadGen.current) cacheIcon(key, icon);
            } catch { }
          });
        } finally {
          if (gen === loadGen.current) setIconsResolving(false);
        }
      } else {
        const raw = await invoke<any[]>('cmd_list_packs', { instanceName, packType: subfolder });
        if (gen !== loadGen.current) return;
        setItems(raw.map((p) => ({
          filename: p.filename,
          name: p.name,
          version: p.version || '',
          version_known: Boolean(p.version),
          provider: !p.provider || p.provider === 'Local' ? t('manager.provider_local') : p.provider,
          project_id: p.project_id || '',
          slug: p.project_id || undefined,
          enabled: typeof p.enabled === 'boolean' ? p.enabled : !p.filename.endsWith('.disabled'),
          description: p.description || '',
          icon: null,
          size: p.file_size,
        })));
        setHasLoaded(true);
        setLoading(false);
        try {
          await fetchPackIcons(raw);
        } finally {
          if (gen === loadGen.current) setIconsResolving(false);
        }
      }
    } catch (e: any) {
      if (gen === loadGen.current) {
        addToast(t('manager.load_error', { label, error: e.toString() }), 'error');
        setLoading(false);
        setIconsResolving(false);
      }
    }
  }, [instanceName, contentType, subfolder, fetchPackIcons, label, cacheIcon]);

  useEffect(() => {
    loadItems();
    setSelectedFilenames(new Set());
    setSearch('');
    setCompatibility({});
  }, [loadItems, mcVersion, loader]);

  // Keep the session cache in sync with local mutations (enable/disable,
  // delete, update) so a tab switch back never shows a stale list.
  useEffect(() => {
    if (hasLoaded) contentListCache.set(contentKey, items);
  }, [items, hasLoaded, contentKey]);

  // Skeleton only for a genuinely cold list, and only after a short delay:
  // a fast load must not flash a loading state at all.
  useEffect(() => {
    if (!loading || hasLoaded) {
      setSkeletonVisible(false);
      return;
    }
    const timer = window.setTimeout(() => setSkeletonVisible(true), 180);
    return () => window.clearTimeout(timer);
  }, [loading, hasLoaded, contentKey]);

  // Watch the instance directory for external file changes; reload list on event.
  // UI-state values are read via refs so opening a context menu / browser does
  // NOT tear down and recreate the backend watcher on every click.
  const skipReloadRef = useRef(false);
  useEffect(() => {
    const shouldSkip = !!(showBrowser || checkingUpdates || updates || contextMenu);
    skipReloadRef.current = shouldSkip;
    if (deferredContentRefresh.current.consume(shouldSkip || isFrozen)) loadItems();
  }, [showBrowser, checkingUpdates, updates, contextMenu, isFrozen, loadItems]);

  useEffect(() => {
    let unlistenFn: (() => void) | undefined;
    let cancelled = false;
    const setup = async () => {
      try {
        // Start watching this instance's content dirs (mods/resourcepacks/shaderpacks)
        await invoke('cmd_watch_instance', { instanceName });
        // The effect may have been cleaned up while the watch command was in
        // flight; make sure no watcher is left behind in that case.
        if (cancelled) {
          invoke('cmd_unwatch_instance').catch(() => {});
          return;
        }
        // Listen for change events
        const { listen } = await import('@tauri-apps/api/event');
        const unlisten = await listen<{ instance: string; subfolder: string }>('instance_dir_changed', (e) => {
          // Only react if the change is in the subfolder we currently display
          if (e.payload.instance !== instanceName) return;
          if (e.payload.subfolder !== subfolder) return;
          // While the launcher is frozen (unfocused during a game), defer the reload
          // — a single loadItems will be triggered by the [isFrozen] effect below
          // when focus returns. This avoids running fetches in the background.
          if (isFrozen) return;
          if (skipReloadRef.current) {
            deferredContentRefresh.current.defer();
            return;
          }
          loadItems();
        });
        if (cancelled) {
          unlisten();
          invoke('cmd_unwatch_instance').catch(() => {});
          return;
        }
        unlistenFn = unlisten;
      } catch { }
    };
    setup();
    return () => {
      cancelled = true;
      if (unlistenFn) unlistenFn();
      invoke('cmd_unwatch_instance').catch(() => {});
    };
  }, [instanceName, subfolder, loadItems, isFrozen]);

  // Batch compatibility check (stage 3, item 16): one backend call classifies
  // every not-yet-classified file into the normalized states, replacing the
  // old per-mod 200 ms polling loop. `compatTick` retriggers after each batch
  // (or failure) so files added later — or left behind by a cancelled run —
  // get picked up, while a failed batch degrades to `unknown` instead of
  // retrying in a loop.
  const compatBusyRef = useRef(false);
  const [compatTick, setCompatTick] = useState(0);

  useEffect(() => {
    // Network work: skipped while the launcher is frozen (game running,
    // window unfocused); the reload-on-thaw cycle resumes the check.
    if (isFrozen) return;
    if (loading || contentType !== 'mod') return;
    const missing = items
      .filter((it) => it.slug && it.slug_verified && compatibility[it.filename] === undefined)
      .map((it) => it.filename);
    if (missing.length === 0 || compatBusyRef.current) return;
    let cancelled = false;
    compatBusyRef.current = true;
    (async () => {
      try {
        const res = await invoke<Array<{ filename: string; status: CompatState }>>(
          'cmd_check_content_compatibilities',
          {
            instanceName,
            subfolder,
            mcVersion: mcVersion ?? null,
            loader: loader ?? null,
            filenames: missing,
          }
        );
        if (cancelled) return;
        setCompatibility((prev) => {
          const next = { ...prev };
          for (const r of res) next[r.filename] = r.status;
          // Files the backend skipped (no Modrinth identity) stay unknown.
          for (const f of missing) if (next[f] === undefined) next[f] = 'unknown';
          return next;
        });
      } catch {
        if (!cancelled) {
          setCompatibility((prev) => {
            const next = { ...prev };
            for (const f of missing) if (next[f] === undefined) next[f] = 'unknown';
            return next;
          });
        }
      } finally {
        compatBusyRef.current = false;
        setCompatTick((tick) => tick + 1);
      }
    })();
    return () => { cancelled = true; };
  }, [items, loading, contentType, mcVersion, loader, instanceName, subfolder, isFrozen, compatibility, compatTick]);

  // When the launcher thaws (focus returns), the file watcher may have queued
  // changes that we ignored. Refresh the list once to pick up any external edits.
  const wasFrozen = useRef(false);
  useEffect(() => {
    if (isFrozen) { wasFrozen.current = true; return; }
    if (wasFrozen.current) {
      wasFrozen.current = false;
      // Single, cheap sync — no heavy work; just the list of items.
      loadItems();
    }
  }, [isFrozen, loadItems]);

  const handleImportResult = useCallback((result: LocalImportResult, sourcePath: string) => {
    const prompt = importPromptForResult(result, sourcePath);
    if (prompt) setImportPrompts((prev) => [...prev, prompt]);

    if (result.status === 'installed' || result.status === 'alreadyInstalled') {
      const message = importStatusMessage(result);
      addToast(t(message.key as Parameters<typeof t>[0], { name: result.filename, folder: label }), message.type);
      loadItems();
      const hintKey = localImportReloadHintKey(result.contentType);
      if (hintKey && !result.requiresActivation && (result.contentType !== 'resourcepack' || isGameRunning)) {
        addToast(t(hintKey as Parameters<typeof t>[0]), 'info');
      }
    }
  }, [isGameRunning, label, loadItems, t]);

  const runLocalImport = useCallback(async (
    sourcePath: string,
    options?: { conflict?: 'replace' | 'keepBoth'; expectedExistingSha256?: string },
  ) => {
    const name = sourcePath.split(/[/\\]/).pop() || sourcePath;
    try {
      const result = await invoke<LocalImportResult>('cmd_install_local_content', {
        instanceName,
        sourcePath,
        subfolder,
        conflict: options?.conflict ?? null,
        expectedExistingSha256: options?.expectedExistingSha256 ?? null,
      });
      handleImportResult(result, sourcePath);
    } catch (error: any) {
      const failure = isLocalImportFailure(error) ? error : { message: String(error) };
      addToast(t(localImportErrorKey(failure.code) as Parameters<typeof t>[0], {
        name,
        error: failure.message ?? failure.code ?? String(error),
      }), 'error');
    }
  }, [handleImportResult, instanceName, subfolder, t]);

  const dismissImportPrompt = useCallback(() => {
    setImportPrompts((prev) => prev.slice(1));
  }, []);

  const resolveImportPrompt = useCallback(async (mode: 'replace' | 'keepBoth' | 'enable') => {
    const prompt = currentImportPrompt;
    if (!prompt || importBusy) return;
    setImportBusy(true);
    try {
      if (prompt.kind === 'activation') {
        await invoke('cmd_set_resource_pack_enabled', {
          instanceName,
          filename: prompt.filename,
          enabled: true,
        });
        addToast(t('manager.local_activation_enabled', { name: prompt.name }), 'success');
        loadItems();
        if (isGameRunning) addToast(t('manager.local_reload_hint'), 'info');
      } else if (prompt.kind === 'conflict') {
        await runLocalImport(prompt.sourcePath, {
          conflict: mode === 'replace' ? 'replace' : 'keepBoth',
          expectedExistingSha256: prompt.result.existingSha256,
        });
      } else {
        await runLocalImport(prompt.sourcePath, {
          conflict: 'keepBoth',
          expectedExistingSha256: prompt.result.existingSha256,
        });
      }
      setImportPrompts((prev) => prev.slice(1));
    } catch (error: any) {
      addToast(t('manager.toggle_error', { error: String(error) }), 'error');
    } finally {
      setImportBusy(false);
    }
  }, [currentImportPrompt, importBusy, instanceName, isGameRunning, loadItems, runLocalImport, t]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      try {
        const w = getCurrentWindow();
        const fn = await w.onDragDropEvent((event) => {
          const e = event.payload;
          if (e.type === 'drop') {
            setDragOver(false);
            if (!e.paths || e.paths.length === 0) return;
            (async () => {
              // The backend validates the extension/type and rejects folders
              // for mods. Sending every dropped path keeps directory drops
              // working for resource packs and shaders.
              for (const filePath of e.paths) {
                await runLocalImport(filePath);
              }
            })();
          } else if (e.type === 'over') {
            setDragOver(true);
          } else if (e.type === 'leave') {
            setDragOver(false);
          }
        });
        if (cancelled) {
          fn();
        } else {
          unlisten = fn;
        }
      } catch { }
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [runLocalImport]);

  useEffect(() => {
    const handler = () => setContextMenu(null);
    window.addEventListener('click', handler);
    return () => window.removeEventListener('click', handler);
  }, []);

  const getSelectedItems = (): ContentItem[] => {
    if (selectedFilenames.size === 0) return [];
    const byName = new Map(items.map((it) => [it.filename, it]));
    return Array.from(selectedFilenames)
      .map((fn) => byName.get(fn))
      .filter((x): x is ContentItem => !!x);
  };

  const toggleEnabled = useCallback(async (item: ContentItem) => {
    try {
      if (subfolder === 'resourcepacks') {
        const newEnabled = !item.enabled;
        await invoke('cmd_set_resource_pack_enabled', {
          instanceName,
          filename: item.filename,
          enabled: newEnabled,
        });
        setItems((prev) => {
          const next = prev.map((it) =>
            it.filename === item.filename ? { ...it, enabled: newEnabled } : it
          );
          const changed = next.find((it) => it.filename === item.filename);
          if (!changed) return next;
          const rest = next.filter((it) => it.filename !== item.filename);
          const active = newEnabled
            ? [changed, ...rest.filter((it) => it.enabled)]
            : rest.filter((it) => it.enabled);
          const disabled = [
            ...rest.filter((it) => !it.enabled),
            ...(newEnabled ? [] : [changed]),
          ].sort(compareContentNames);
          return [...active, ...disabled];
        });
        if (newEnabled && isGameRunning) addToast(t('manager.local_reload_hint'), 'info');
        return;
      }

      const dir = await invoke<string>('cmd_get_instance_dir', { instanceName });
      const itemDir = `${dir}/${subfolder}`;
      const newEnabled = !item.enabled;
      const newName = newEnabled ? item.filename.replace(/\.disabled$/, '') : `${item.filename}.disabled`;
      await invoke('cmd_rename_file', { from: `${itemDir}/${item.filename}`, to: `${itemDir}/${newName}` });
      // Rename sidecar metadata too (stored in hidden .index/ folder)
      try {
        const oldStem = item.filename.replace(/\.(jar|zip)(\.disabled)?$/, '').replace(/\.disabled$/, '');
        const newStem = newName.replace(/\.(jar|zip)(\.disabled)?$/, '').replace(/\.disabled$/, '');
        const oldSidecar = `${itemDir}/.index/${oldStem}.voidlauncher.json`;
        const newSidecar = `${itemDir}/.index/${newStem}.voidlauncher.json`;
        if (oldSidecar !== newSidecar) {
          await invoke('cmd_rename_file', { from: oldSidecar, to: newSidecar });
        }
      } catch { }
      setItems((prev) => prev.map((it) => it.filename === item.filename ? { ...it, filename: newName, enabled: newEnabled } : it));
      // A mod toggle renames `foo.jar` <-> `foo.jar.disabled`. Keep the
      // selection attached to the renamed entry so actions (and the export
      // count) continue to refer to the file the user selected.
      setSelectedFilenames((prev) => {
        if (!prev.has(item.filename)) return prev;
        const next = new Set(prev);
        next.delete(item.filename);
        next.add(newName);
        return next;
      });
      const oldIconKey = `file:${item.filename}`;
      const cachedIcon = getIcon(oldIconKey);
      if (cachedIcon) {
        setIcon(`file:${newName}`, cachedIcon);
      }
    } catch (e: any) { addToast(t('manager.toggle_error', { error: e.toString() }), 'error'); }
  }, [instanceName, subfolder, getIcon, setIcon, isGameRunning, t]);

  const moveResourcePack = useCallback(async (item: ContentItem, direction: 'up' | 'down') => {
    if (reorderingRef.current) return;
    const reordered = moveActiveContent(items, item.filename, direction);
    if (!reordered) return;
    reorderingRef.current = true;
    setReordering(true);
    const previous = items;
    setItems(reordered);
    try {
      // options.txt stores low -> high priority; the UI shows high -> low.
      await invoke('cmd_set_resource_packs_order', {
        instanceName,
        filenames: resourcePacksOptionsOrder(reordered),
      });
    } catch (e: any) {
      setItems(previous);
      addToast(t('manager.reorder_error', { error: e.toString() }), 'error');
    } finally {
      reorderingRef.current = false;
      setReordering(false);
    }
  }, [items, instanceName, t]);

  const toggleSelectedEnabled = async () => {
    const selected = getSelectedItems();
    if (selected.length === 0) return;
    for (const item of selected) {
      await toggleEnabled(item);
    }
    setSelectedFilenames(new Set());
  };

  const requestRemoveSelected = () => {
    const selected = getSelectedItems();
    if (selected.length === 0) return;
    setRemoveTargets(selected.map((item) => item.filename));
  };

  const requestRemoveOne = (filename: string) => {
    setRemoveTargets([filename]);
  };

  const confirmRemove = async () => {
    if (!removeTargets || removing) return;
    setRemoving(true);
    try {
      for (const filename of removeTargets) {
        await removeSingleItem(filename);
      }
      setSelectedFilenames(new Set());
      await loadItems();
    } finally {
      setRemoving(false);
      setRemoveTargets(null);
    }
  };

  const removeSingleItem = async (filename: string) => {
    try {
      const dir = await invoke<string>('cmd_get_instance_dir', { instanceName });
      const itemPath = `${dir}/${subfolder}/${filename}`;
      await invoke('cmd_delete_file', { path: itemPath });
      // Also remove sidecar metadata file (stored in hidden .index/ folder)
      const sidecarStem = filename.replace(/\.(jar|zip)(\.disabled)?$/, '').replace(/\.disabled$/, '');
      const sidecarPath = `${dir}/${subfolder}/.index/${sidecarStem}.voidlauncher.json`;
      try { await invoke('cmd_delete_file', { path: sidecarPath }); } catch { }
      const legacySidecar = `${dir}/${subfolder}/${sidecarStem}.voidlauncher.json`;
      try { await invoke('cmd_delete_file', { path: legacySidecar }); } catch { }
    } catch (e: any) { addToast(t('manager.remove_error', { name: filename, error: e.toString() }), 'error'); }
  };

  const handleAddLocalFile = async () => {
    const ext = contentType === 'mod' ? 'jar' : 'zip';
    const selected = await openFileDialog({
      title: t('manager.add_file_dialog', { label }),
      filters: [{ name: label, extensions: [ext] }],
      multiple: true,
    });
    if (!selected || selected.length === 0) return;
    const files = Array.isArray(selected) ? selected : [selected];
    for (const filePath of files) {
      await runLocalImport(filePath);
    }
  };

  const handleAddLocalFolder = async () => {
    const selected = await openFileDialog({
      title: t('manager.add_folder_dialog', { label }),
      directory: true,
      multiple: false,
    });
    if (!selected || Array.isArray(selected)) return;
    const folderPath = selected.replace(/[\\/]+$/, '');
    await runLocalImport(folderPath);
  };

  const handleCheckUpdates = async () => {
    if (checkingUpdates) return;
    const files = updateCheckFiles(selectedFilenames);
    startUpdateCheck(updateCheckKey);
    addToast(
      t('manager.checking_updates', {
        count: (files?.length ?? items.length).toString(),
      }),
      'info',
    );
    try {
      const results = await invoke<any[]>('cmd_check_mod_updates', {
        instanceName,
        mcVersion: mcVersion ?? null,
        loader: contentType === 'mod' ? (loader ?? null) : null,
        packType: subfolder,
        files,
      });
      const found: UpdateInfo[] = (results || []).map((r: any) => ({
        name: r.name,
        oldVersion: r.old_version,
        newVersion: r.new_version,
        downloadUrl: r.download_url,
        filename: r.new_filename,
        oldFilename: r.filename,
        projectId: r.project_id,
        versionId: r.version_id,
        expectedSha1: r.expected_sha1 || '',
        provider: r.provider === 'curseforge' ? 'curseforge' : 'modrinth',
        fileId: r.file_id ?? null,
      }));
      succeedUpdateCheck(updateCheckKey, found);
      if (found.length === 0) addToast(t('common.up_to_date'), 'success');
    } catch (e: any) {
      failUpdateCheck(updateCheckKey);
      addToast(t('manager.update_error', { name: '', error: e.toString() }), 'error');
    }
  };

  // Selective updates must not spray toasts across the screen (owner wave 25):
  // successes stay quiet (the row leaves the dialog, the list refreshes),
  // failures collect into ONE toast — count in brackets when several failed
  // within the debounce window — while every detail goes to the launcher log.
  const updateFailuresRef = useRef<{ name: string; error: string }[]>([]);
  const updateFailureTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const flushUpdateFailures = () => {
    const failures = updateFailuresRef.current;
    updateFailuresRef.current = [];
    updateFailureTimerRef.current = null;
    if (failures.length === 0) return;
    if (failures.length === 1) {
      addToast(t('manager.update_error', { name: failures[0].name, error: failures[0].error }), 'error');
    } else {
      addToast(t('manager.update_failed_many', { count: failures.length.toString() }), 'error');
    }
  };
  const reportUpdateFailure = (name: string, error: string) => {
    logUiMessage(t('manager.update_error', { name, error }), 'error', 'ui');
    updateFailuresRef.current.push({ name, error });
    if (updateFailureTimerRef.current != null) clearTimeout(updateFailureTimerRef.current);
    updateFailureTimerRef.current = setTimeout(flushUpdateFailures, 900);
  };

  const isModUpdate = subfolder === 'mods';

  // ---------------------------------------------------------------------
  // Mod updates: analyze the new versions as replacements first, then publish
  // the reviewed batch. Resource packs and shaders keep the legacy single-file
  // path because the mod compatibility review does not apply to them.
  // ---------------------------------------------------------------------

  const closeUpdateReview = () => {
    if (applyingUpdates) return;
    updateReviewReqRef.current += 1;
    setUpdateReview(null);
    setAllowUpdateConflicts(false);
  };

  const currentReviewUpdates = (review: UpdateReviewState): UpdateInfo[] => {
    if (review.scope === 'all') return updates ?? [];
    const oldFilename = review.updates[0]?.oldFilename;
    return (updates ?? []).filter((update) => update.oldFilename === oldFilename);
  };

  const openUpdateReview = async (reviewUpdates: UpdateInfo[], scope: 'single' | 'all') => {
    if (reviewUpdates.length === 0 || applyingUpdates) return;
    const selected = [...reviewUpdates];
    const request = buildUpdateReviewRequest(selected);
    const signature = request.signature;
    const requestId = ++updateReviewReqRef.current;
    setAllowUpdateConflicts(false);
    setUpdateReview({ updates: selected, scope, signature, compatibility: null, busy: true, error: null });
    try {
      const payload = await invoke<unknown>('cmd_analyze_install_compatibility', {
        instanceName,
        candidates: request.candidates,
        replacedFilenames: request.replacedFilenames,
        purpose: 'update',
      });
      const validation = validateInstallCompatibility(payload);
      if (!validation.ok) throw new Error(validation.error);
      if (requestId !== updateReviewReqRef.current) return;
      setUpdateReview((current) => current && current.signature === signature
        ? { ...current, compatibility: validation.value, busy: false }
        : current);
    } catch (error: any) {
      if (requestId !== updateReviewReqRef.current) return;
      const message = error instanceof Error ? error.message : String(error);
      setUpdateReview((current) => current && current.signature === signature
        ? { ...current, busy: false, error: message }
        : current);
    }
  };

  const applyReviewedUpdates = async () => {
    const review = updateReview;
    if (!review || applyingUpdates) return;
    const compatibility = review.compatibility;
    if (!compatibility) return;
    if (!canApplyReviewedUpdates({
      reviewedSignature: review.signature,
      currentUpdates: currentReviewUpdates(review),
      findings: compatibility.preInstallFindings,
      busy: review.busy,
      hasSnapshot: Boolean(compatibility.snapshotFingerprint),
      allowConfirmed: allowUpdateConflicts,
    })) return;

    const attempted = review.updates;
    setApplyingUpdates(true);
    setUpdateProgress({ current: 0, total: attempted.length });
    const items = attempted.map((update) => ({
      downloadUrl: update.downloadUrl,
      fileName: update.filename,
      subfolder,
      projectId: update.projectId,
      projectName: update.name || null,
      versionId: update.versionId,
      versionNumber: update.newVersion,
      provider: update.provider,
      oldFilename: update.oldFilename,
      expectedSha1: update.expectedSha1 || '',
      fileId: update.fileId ?? null,
      requestId: nextUpdateRequestId(),
    }));
    const successes: string[] = [];
    const errors: { name: string; error: string }[] = [];
    let snapshotChanged = false;
    try {
      const results = await invoke<Array<{
        success: boolean;
        fileName: string | null;
        error: string | null;
        snapshotChanged: boolean;
      }>>('cmd_download_compatibility_batch', {
        instanceName,
        expectedModSnapshot: compatibility.snapshotFingerprint,
        items,
      });
      for (const [index, result] of results.entries()) {
        const update = attempted[index];
        if (!update) break;
        if (result.success) {
          successes.push(update.name);
          removeUpdate(updateCheckKey, update.oldFilename);
        } else {
          errors.push({ name: update.name, error: result.error ?? t('manager.update_error_unknown') });
        }
        if (result.snapshotChanged) {
          snapshotChanged = true;
          break;
        }
      }
      // The backend stops before an item whose snapshot is stale; the rest of
      // the batch was never attempted.
      if (results.length < attempted.length && !snapshotChanged) snapshotChanged = true;
    } catch (error: any) {
      const message = error?.toString?.() ?? String(error);
      if (message.toLowerCase().includes('changed after compatibility review')) {
        snapshotChanged = true;
      } else {
        errors.push(...attempted.map((update) => ({ name: update.name, error: message })));
      }
    } finally {
      setApplyingUpdates(false);
      setUpdateProgress(null);
      setUpdateReview(null);
      setAllowUpdateConflicts(false);
    }

    loadItems();

    if (snapshotChanged) {
      const notice = updateReviewNotice('snapshotChanged');
      addToast(t(notice.messageKey, {
        success: successes.length.toString(),
      }), notice.severity);
      return;
    }
    if (errors.length === 0) {
      if (review.scope === 'all') {
        addToast(t('manager.updated_all_success', { count: successes.length.toString() }), 'success');
        dismissUpdateCheck(updateCheckKey);
      } else {
        const done = attempted[0];
        if (done) logUiMessage(t('manager.updated_toast', { name: done.name, version: done.newVersion }), 'info', 'ui');
        if ((updates?.length ?? 0) <= attempted.length) dismissUpdateCheck(updateCheckKey);
      }
      return;
    }
    for (const err of errors) {
      logUiMessage(t('manager.update_error', { name: err.name, error: err.error }), 'error', 'ui');
    }
    if (review.scope === 'all') {
      addToast(errors.length === attempted.length
        ? t('manager.updated_all_failed')
        : t('manager.updated_all_partial', { success: successes.length.toString(), failed: errors.length.toString() }), 'error');
      dismissUpdateCheck(updateCheckKey);
    } else if (errors[0]) {
      reportUpdateFailure(errors[0].name, errors[0].error);
    }
  };

  // ---------------------------------------------------------------------
  // Legacy single-file updates (resource packs / shaders).
  // ---------------------------------------------------------------------

  const applyLegacyUpdate = async (update: UpdateInfo, silent = false) => {
    setDownloadingMods((prev) => new Set(prev).add(update.filename));
    try {
      await invoke('cmd_download_to_folder', {
        instanceName,
        downloadUrl: update.downloadUrl,
        fileName: update.filename,
        subfolder,
        projectId: update.projectId,
        projectName: update.name || null,
        versionId: update.versionId,
        versionNumber: update.newVersion,
        provider: update.provider,
        oldFilename: update.oldFilename,
        expectedSha1: update.expectedSha1 || '',
        fileId: update.fileId ?? null,
        requestId: null,
      });
      if (!silent) logUiMessage(t('manager.updated_toast', { name: update.name, version: update.newVersion }), 'info', 'ui');
      removeUpdate(updateCheckKey, update.oldFilename);
      loadItems();
    } catch (e: any) {
      if (silent) logUiMessage(t('manager.update_error', { name: update.name, error: e.toString() }), 'error', 'ui');
      else reportUpdateFailure(update.name, e.toString());
    }
    setDownloadingMods((prev) => { const next = new Set(prev); next.delete(update.filename); return next; });
    return { name: update.name, success: true };
  };

  const applyLegacyAllUpdates = async () => {
    if (!updates) return;
    abortUpdatesRef.current = false;
    setStoppingUpdates(false);
    const total = updates.length;
    setUpdateProgress({ current: 0, total });
    const successes: string[] = [];
    const errors: { name: string; error: string }[] = [];
    for (const u of updates) {
      if (abortUpdatesRef.current) break;
      try {
        await invoke('cmd_download_to_folder', {
          instanceName,
          downloadUrl: u.downloadUrl,
          fileName: u.filename,
          subfolder,
          projectId: u.projectId,
          projectName: u.name || null,
          versionId: u.versionId,
          versionNumber: u.newVersion,
          provider: u.provider,
          oldFilename: u.oldFilename,
          expectedSha1: u.expectedSha1 || '',
          fileId: u.fileId ?? null,
          requestId: null,
        });
        successes.push(u.name);
      } catch (e: any) { errors.push({ name: u.name, error: e.toString() }); }
      setUpdateProgress((prev) => prev ? { ...prev, current: prev.current + 1 } : null);
    }
    const aborted = abortUpdatesRef.current;
    abortUpdatesRef.current = false;
    setStoppingUpdates(false);
    setUpdateProgress(null);
    dismissUpdateCheck(updateCheckKey);
    loadItems();
    if (aborted) {
      addToast(t('manager.updates_cancelled'), 'info');
      return;
    }
    if (errors.length === 0) {
      addToast(t('manager.updated_all_success', { count: successes.length.toString() }), 'success');
    } else {
      // Keep the toast to one short line; the per-mod details belong in the
      // log (owner wave 25 — a wall of error text covers the launcher).
      for (const err of errors) {
        logUiMessage(t('manager.update_error', { name: err.name, error: err.error }), 'error', 'ui');
      }
      addToast(errors.length === total
        ? t('manager.updated_all_failed')
        : t('manager.updated_all_partial', { success: successes.length.toString(), failed: errors.length.toString() }), 'error');
    }
  };

  const handleApplyUpdate = (update: UpdateInfo) => {
    if (isModUpdate) {
      void openUpdateReview([update], 'single');
      return;
    }
    void applyLegacyUpdate(update);
  };

  const handleApplyAllUpdates = () => {
    if (!updates) return;
    if (isModUpdate) {
      void openUpdateReview([...updates], 'all');
      return;
    }
    void applyLegacyAllUpdates();
  };

  const updatesBusy = updateProgress !== null || downloadingMods.size > 0 || applyingUpdates;

  // A changed update list (another check, a removed row) invalidates a review
  // that was produced for the previous versions.
  useEffect(() => {
    if (!updateReview || applyingUpdates) return;
    if (updateSelectionSignature(currentReviewUpdates(updateReview)) !== updateReview.signature) {
      updateReviewReqRef.current += 1;
      setUpdateReview(null);
      setAllowUpdateConflicts(false);
      const notice = updateReviewNotice('staleReview');
      addToast(t(notice.messageKey), notice.severity);
    }
  }, [updates, updateReview, applyingUpdates]);

  // Per-item progress for the reviewed batch: the backend announces each item
  // right before its transaction starts.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    import('@tauri-apps/api/event')
      .then(({ listen }) => listen<{ requestId: string }>('content_install_batch_item_started', () => {
        setUpdateProgress((prev) => prev && prev.current < prev.total
          ? { ...prev, current: prev.current + 1 }
          : prev);
      }))
      .then((fn) => { if (disposed) fn(); else unlisten = fn; })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // The operation may finish while the confirmation is open. Do not leave a
  // stale "close and interrupt?" dialog over an already completed update.
  useEffect(() => {
    if (!updatesBusy) setConfirmCloseUpdates(false);
  }, [updatesBusy]);

  const requestCloseUpdates = () => {
    if (applyingUpdates) return;
    if (updateReview) {
      closeUpdateReview();
      return;
    }
    if (stoppingUpdates) return;
    if (updatesBusy) {
      setConfirmCloseUpdates(true);
    } else {
      dismissUpdateCheck(updateCheckKey);
    }
  };

  const confirmAbortUpdates = () => {
    // There is no safe way to abort an in-flight Tauri command from the
    // renderer. Stop before the next file and keep the modal/progress visible
    // until that current file has actually finished — never claim an instant
    // cancellation while bytes are still arriving.
    abortUpdatesRef.current = true;
    setStoppingUpdates(true);
    setConfirmCloseUpdates(false);
  };

  const updateReviewCanApply = updateReview
    ? canApplyReviewedUpdates({
      reviewedSignature: updateReview.signature,
      currentUpdates: currentReviewUpdates(updateReview),
      findings: updateReview.compatibility?.preInstallFindings ?? null,
      busy: updateReview.busy || updateReview.compatibility === null,
      hasSnapshot: Boolean(updateReview.compatibility?.snapshotFingerprint),
      allowConfirmed: allowUpdateConflicts,
    })
    : false;

  const filtered = useMemo(() => {
    const query = search.toLowerCase();
    return items.filter(
      (p) =>
        p.name.toLowerCase().includes(query) ||
        p.filename.toLowerCase().includes(query),
    );
  }, [items, search]);

  const handleRowClick = useCallback((filename: string, e: { ctrlKey: boolean; metaKey: boolean }) => {
    if (e.ctrlKey || e.metaKey) {
      setSelectedFilenames((prev) => {
        const next = new Set(prev);
        if (next.has(filename)) next.delete(filename);
        else next.add(filename);
        return next;
      });
    } else {
      setSelectedFilenames((prev) => {
        if (prev.size === 1 && prev.has(filename)) return new Set();
        return new Set([filename]);
      });
    }
  }, []);

  const handleRowContext = useCallback((e: React.MouseEvent, filename: string) => {
    setContextMenu({ x: e.clientX, y: e.clientY, filename });
  }, []);

  const selectedItems = useMemo(getSelectedItems, [items, selectedFilenames]);
  const hasSelection = selectedFilenames.size > 0;

  const openProvenance = async (item: ContentItem) => {
    setProvenanceOpen(true);
    setProvenance(null);
    setProvenanceAuthors(item.authors ?? []);
    setProvenanceError(null);
    setProvenanceLoading(true);
    try {
      const report = await invoke<ContentProvenance>('cmd_content_provenance', {
        instanceName,
        contentType,
        filename: item.filename,
      });
      setProvenance(report);
    } catch (e: any) {
      setProvenanceError(String(e));
    } finally {
      setProvenanceLoading(false);
    }
  };
  const activeResourcePacks = useMemo(() => items.filter((it) => it.enabled), [items]);
  const selectedResourcePackPos =
    subfolder === 'resourcepacks' && selectedItems.length === 1 && selectedItems[0].enabled
      ? activeResourcePacks.findIndex((it) => it.filename === selectedItems[0].filename)
      : -1;
  const resourcePackMoveUpDisabled = reordering || selectedResourcePackPos <= 0;
  const resourcePackMoveDownDisabled =
    reordering || selectedResourcePackPos < 0 || selectedResourcePackPos >= activeResourcePacks.length - 1;
  const compatTarget = useMemo(
    () => [mcVersion ? `MC ${mcVersion}` : '', loader && loader !== 'Vanilla' ? loader : ''].filter(Boolean).join(' / '),
    [mcVersion, loader]
  );

  if (showBrowser) {
    // Normalize: lowercase + underscore→dash so fabric mod ids (e.g. "My_Cool_Mod")
    // match Modrinth slugs ("my-cool-mod"). Both original and normalized are stored
    // so the set works either way.
    const normalizeSlug = (s: string) => s.toLowerCase().replace(/_/g, '-');
    // For name matching, also treat dashes as spaces so a filename-derived name
    // like "3d-skin-layers" matches the Modrinth title "3D Skin Layers".
    const normalizeName = (s: string) => s.toLowerCase().replace(/[-_]+/g, ' ').replace(/\s+/g, ' ').trim();
    // Provider-aware installed keys: a project id/name is only unique inside
    // its catalog. The display provider is localized for local files, which
    // deliberately maps to "unknown" and never matches a catalog project.
    const normalizeProvider = (provider: string) => {
      const p = provider.toLowerCase();
      return p === 'modrinth' || p === 'curseforge' || p === 'local' ? p : 'unknown';
    };
    const installedIds = new Set(
      items.flatMap((it) => {
        const provider = normalizeProvider(it.provider);
        const ids: string[] = [];
        const values = [it.project_id, it.slug].filter(
          (value): value is string => Boolean(value),
        );
        for (const value of values) {
          ids.push(`provider:${provider}:${normalizeSlug(value)}`);
        }
        if (it.name) {
          ids.push(`name:${provider}:${normalizeName(it.name)}`);
          // Also add narrower variants: just slug-normalized name helps when
          // Modrinth slug and item slug happen to match space-for-dash.
          const slugForm = normalizeSlug(it.name);
          if (slugForm !== normalizeName(it.name)) {
            ids.push(`name:${provider}:${slugForm}`);
          }
        }
        return ids;
      })
    );
    return (
      <ContentBrowser
        instanceName={instanceName}
        contentType={contentType}
        mcVersion={mcVersion}
        loader={loader}
        onClose={() => setShowBrowser(false)}
        onInstalled={loadItems}
        installedProjectIds={installedIds}
      />
    );
  }

  return (
    <div style={{ flex: 1, display: 'flex', overflow: 'hidden' }}>
      {/* Main table */}
      <div className={`content-manager__pane${cardsView ? ' content-manager__pane--glassless' : ''}`} style={{ flex: 1, display: 'flex', flexDirection: 'column', overflow: 'hidden' }}>
        {/* Header */}
        <div style={{ padding: 'var(--space-md) var(--space-2xl)', display: 'flex', alignItems: 'center', gap: 'var(--space-md)', borderBottom: '1px solid var(--surface-border)', flexShrink: 0 }}>
          <h2 style={{ fontSize: 'var(--font-size-lg)', fontWeight: 600, margin: 0, flex: 1 }}>
            {label} <span style={{ fontWeight: 400, color: 'var(--text-tertiary)', fontSize: 'var(--font-size-sm)' }}>{t('packs.installed_count', { n: items.length.toString() })}</span>
          </h2>
        </div>

        {/* Table header — column labels have no meaning for the card list */}
        {!cardsView && (
        <div className="content-table-head" style={{
                    display: 'grid', gridTemplateColumns: '28px 36px 1fr 1fr 80px 28px',
          padding: '6px var(--space-2xl)', borderBottom: '1px solid var(--surface-border)',
          fontSize: 'var(--font-size-xs)', fontWeight: 600, color: 'var(--text-tertiary)',
          flexShrink: 0,
        }}>
          <div style={{ textAlign: 'center' }}>{t('manager.column_on')}</div>
          <div></div>
          <div>{t('manager.column_name')}</div>
          <div>{t('manager.column_version')}</div>
          <div>{t('manager.column_provider')}</div>
          <div></div>
        </div>
        )}

        {/* Table body */}
        <div style={{ flex: 1, overflowY: 'auto', ...(dragOver ? { background: 'var(--primary-dim)', border: '2px dashed var(--primary)' } : {}) }}>
          {loading && !hasLoaded ? (
            skeletonVisible ? (
            cardsView ? (
              <div className="glass-row-list" style={{ padding: 'var(--space-sm) var(--space-lg)', display: 'flex', flexDirection: 'column', gap: 'var(--space-xs)' }}>
                {[1, 2, 3, 4, 5, 6].map((i) => (
                  <div key={i} className="glass-card" style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-sm)', padding: '8px var(--space-lg)' }}>
                    <div style={{ width: 16, height: 16, borderRadius: 3, background: 'var(--surface-glass)', flexShrink: 0 }} />
                    <div style={{ width: 28, height: 28, borderRadius: 4, background: 'var(--surface-glass)', flexShrink: 0 }} />
                    <div style={{ width: '40%', height: 14, borderRadius: 4, background: 'var(--surface-glass)' }} />
                  </div>
                ))}
              </div>
            ) : (
            <div style={{ padding: 'var(--space-md) var(--space-2xl)' }}>
              {[1, 2, 3, 4, 5].map((i) => (
                <div key={i} style={{ display: 'grid', gridTemplateColumns: '28px 36px 1fr 1fr 80px 28px', padding: '7px var(--space-2xl)', alignItems: 'center', borderBottom: '1px solid var(--surface-border)' }}>
                  <div style={{ width: 16, height: 16, borderRadius: 3, background: 'var(--surface-glass)', justifySelf: 'center' }} />
                  <div style={{ width: 28, height: 28, borderRadius: 4, background: 'var(--surface-glass)', justifySelf: 'center' }} />
                  <div style={{ width: '60%', height: 14, borderRadius: 4, background: 'var(--surface-glass)' }} />
                  <div style={{ width: 60, height: 14, borderRadius: 4, background: 'var(--surface-glass)' }} />
                  <div style={{ width: 50, height: 14, borderRadius: 4, background: 'var(--surface-glass)' }} />
                  <div></div>
                </div>
              ))}
            </div>
            )
            ) : (
              <div style={{ minHeight: 160 }} />
            )
          ) : filtered.length === 0 ? (
            <div style={{ padding: 40, textAlign: 'center', color: 'var(--text-secondary)', fontSize: 'var(--font-size-sm)' }}>
              <Package size={32} style={{ opacity: 0.5, marginBottom: 'var(--space-sm)' }} />
              <div>{items.length === 0 ? t('manager.empty', { label: label.toLowerCase() }) : t('manager.empty_search')}</div>
            </div>
          ) : cardsView ? (
            <div className="glass-row-list" style={{ padding: 'var(--space-sm) var(--space-lg)', display: 'flex', flexDirection: 'column', gap: 'var(--space-xs)' }}>
              {filtered.map((item) => (
                <ContentCardRow
                  key={item.filename}
                  item={item}
                  isSelected={selectedFilenames.has(item.filename)}
                  iconsResolving={iconsResolving}
                  compatState={contentType === 'mod' ? compatibility[item.filename] : undefined}
                  compatTarget={compatTarget}
                  onRowClick={handleRowClick}
                  onContext={handleRowContext}
                  onToggle={toggleEnabled}
                />
              ))}
            </div>
          ) : (
            filtered.map((item, idx) => (
              <ContentRow
                key={item.filename}
                item={item}
                idx={idx}
                isSelected={selectedFilenames.has(item.filename)}
                iconsResolving={iconsResolving}
                compatState={contentType === 'mod' ? compatibility[item.filename] : undefined}
                compatTarget={compatTarget}
                onRowClick={handleRowClick}
                onContext={handleRowContext}
                onToggle={toggleEnabled}
              />
            ))
          )}
        </div>

        {/* Bottom bar */}
        <div style={{ padding: '6px var(--space-2xl)', borderTop: '1px solid var(--surface-border)', display: 'flex', gap: 'var(--space-sm)', alignItems: 'center', flexShrink: 0 }}>
          <div style={{ position: 'relative', flex: '1 1 300px', maxWidth: 300, minWidth: 0 }}>
            <Search size={14} style={{ position: 'absolute', left: 10, top: '50%', transform: 'translateY(-50%)', color: 'var(--text-tertiary)', zIndex: 1, pointerEvents: 'none' }} />
            <input className="input" type="text" value={search} onChange={(e) => setSearch(e.target.value)}
              placeholder={SEARCH_PLACEHOLDERS[contentType]}
              aria-label={SEARCH_PLACEHOLDERS[contentType]}
              style={{ paddingLeft: 32, fontSize: 'var(--font-size-sm)' }} />
          </div>
          {hasSelection && (
            <span style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', flexShrink: 0, whiteSpace: 'nowrap', fontVariantNumeric: 'tabular-nums' }}>{t('common.items_selected', { n: selectedFilenames.size.toString() })}</span>
          )}
          <div style={{ flex: 1 }} />
          <Button size="sm" variant="ghost" onClick={loadItems} disabled={loading} style={{ minWidth: 80, flexShrink: 0 }}>
            <RefreshIcon spinning={loading} minimumMs={BUILDS_REFRESH_MIN_SPIN_MS} />
            {t('common.refresh')}
          </Button>
        </div>

      </div>

      {/* Right actions panel */}
      <div className="content-actions" style={{ width: 200, flexShrink: 0, borderLeft: '1px solid var(--surface-border)', padding: 'var(--space-md)', display: 'flex', flexDirection: 'column', gap: 'var(--space-sm)' }}>
        <Button size="sm" variant="secondary" onClick={() => setShowBrowser(true)} style={{ width: '100%', whiteSpace: 'normal' }}>
          <Download size={14} style={{ flexShrink: 0 }} /> {t('common.download')} {label.toLowerCase()}
        </Button>
        <Button size="sm" variant="ghost" onClick={handleAddLocalFile} style={{ width: '100%', whiteSpace: 'normal' }}>
          <Package size={14} style={{ flexShrink: 0 }} /> {t('manager.add_file_btn')}
        </Button>
        {contentType !== 'mod' && (
          <Button size="sm" variant="ghost" onClick={handleAddLocalFolder} style={{ width: '100%', whiteSpace: 'normal' }}>
            <FolderOpen size={14} style={{ flexShrink: 0 }} /> {t('manager.add_folder_btn')}
          </Button>
        )}
        <div style={{ height: 1, background: 'var(--surface-border)', margin: '4px 0' }} />
        <Button data-testid="content-check-updates" size="sm" variant="ghost" onClick={handleCheckUpdates} disabled={checkingUpdates} style={{ width: '100%', whiteSpace: 'normal' }}>
          <RefreshIcon spinning={checkingUpdates} minimumMs={BUILDS_REFRESH_MIN_SPIN_MS} style={{ flexShrink: 0 }} />
          {t('common.check_updates')}
        </Button>
        {hasSelection && (
          <>
            <Button size="sm" variant="ghost" onClick={toggleSelectedEnabled} style={{ width: '100%', whiteSpace: 'normal' }}>
              {selectedItems.every((m) => m.enabled) ? t('common.disable') : t('common.enable')}{selectedFilenames.size > 1 ? ` (${selectedFilenames.size})` : ''}
            </Button>
            <Button size="sm" variant="ghost" onClick={requestRemoveSelected} style={{ width: '100%', color: 'var(--color-danger)', whiteSpace: 'normal' }}>
              <Trash2 size={14} style={{ flexShrink: 0 }} /> {t('common.remove')}{selectedFilenames.size > 1 ? ` (${selectedFilenames.size})` : ''}
            </Button>
          </>)}
        {subfolder === 'resourcepacks' && selectedResourcePackPos >= 0 && (
          <>
            <div style={{ height: 1, background: 'var(--surface-border)', margin: '4px 0' }} />
            <div style={{ display: 'flex', gap: 4 }}>
              <Tooltip content={t('manager.move_up_priority')}>
                <span
                  style={{
                    display: 'flex',
                    flex: 1,
                    minWidth: 0,
                    cursor: resourcePackMoveUpDisabled ? 'not-allowed' : undefined,
                  }}
                >
                  <Button
                    size="sm"
                    variant="ghost"
                    style={{
                      flex: 1,
                      minWidth: 0,
                      whiteSpace: 'normal',
                      pointerEvents: resourcePackMoveUpDisabled ? 'none' : undefined,
                    }}
                    disabled={resourcePackMoveUpDisabled}
                    onClick={() => moveResourcePack(selectedItems[0], 'up')}
                  >
                    <ChevronUp size={14} style={{ flexShrink: 0 }} /> {t('manager.move_up')}
                  </Button>
                </span>
              </Tooltip>
              <Tooltip content={t('manager.move_down_priority')}>
                <span
                  style={{
                    display: 'flex',
                    flex: 1,
                    minWidth: 0,
                    cursor: resourcePackMoveDownDisabled ? 'not-allowed' : undefined,
                  }}
                >
                  <Button
                    size="sm"
                    variant="ghost"
                    style={{
                      flex: 1,
                      minWidth: 0,
                      whiteSpace: 'normal',
                      pointerEvents: resourcePackMoveDownDisabled ? 'none' : undefined,
                    }}
                    disabled={resourcePackMoveDownDisabled}
                    onClick={() => moveResourcePack(selectedItems[0], 'down')}
                  >
                    <ChevronDown size={14} style={{ flexShrink: 0 }} /> {t('manager.move_down')}
                  </Button>
                </span>
              </Tooltip>
            </div>
          </>
        )}
        {hasSelection && selectedItems.length === 1 && (
          <>
            <div style={{ height: 1, background: 'var(--surface-border)', margin: '4px 0' }} />
            <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', lineHeight: 1.5 }}>
              <div><strong>{t('manager.detail_file')}</strong> {selectedItems[0].filename}</div>
              <div><strong>{t('manager.detail_version')}</strong> {modVersionLabel(selectedItems[0].version, selectedItems[0].version_known, t('manager.version_unknown'))}</div>
              {selectedItems[0].provider && <div><strong>{t('manager.detail_provider')}</strong> {selectedItems[0].provider}</div>}
              {(() => {
                const loaders = normalizeModLoaders(selectedItems[0].loaders);
                if (loaders.length === 0) return null;
                return (
                  <div>
                    <strong>
                      {t(loaders.length === 1 ? 'manager.detail_loader' : 'manager.detail_loaders')}
                    </strong>{' '}
                    {loaders.join(' / ')}
                  </div>
                );
              })()}
              <Button
                size="sm"
                variant="ghost"
                style={{ marginTop: 4, paddingLeft: 0 }}
                onClick={() => void openProvenance(selectedItems[0])}
              >
                <Info size={13} /> {t('manager.provenance_button')}
              </Button>
            </div>
          </>
        )}
        <div style={{ flex: 1 }} />
        <div style={{ height: 1, background: 'var(--surface-border)', margin: '4px 0' }} />
        {contentType === 'mod' && (
          <Button size="sm" variant="ghost" onClick={() => setShowExport(true)} style={{ width: '100%', whiteSpace: 'normal' }}>
            <List size={14} style={{ flexShrink: 0 }} /> {t('mod_export.button')}
          </Button>
        )}
        <Button size="sm" variant="ghost" onClick={onOpenFolder} style={{ width: '100%' }}>
          <FolderOpen size={14} /> {t('common.open_folder')}
        </Button>
      </div>

      {/* Context menu */}
      {contextMenu && (() => {
        const ctxItem = items.find((it) => it.filename === contextMenu.filename);
        const ctxActive = items.filter((it) => it.enabled);
        const ctxPos = ctxItem
          ? ctxActive.findIndex((it) => it.filename === ctxItem.filename)
          : -1;
        return (
        <div style={{ position: 'fixed', left: contextMenu.x, top: contextMenu.y, zIndex: 9999, background: 'var(--surface-elevated)', border: '1px solid var(--surface-border)', borderRadius: 'var(--radius-md)', padding: 4, minWidth: 160, boxShadow: '0 8px 24px rgba(0,0,0,0.4)' }}>
          <button style={{ display: 'block', width: '100%', padding: '6px 12px', border: 'none', background: 'none', color: 'var(--text-primary)', fontSize: 'var(--font-size-sm)', textAlign: 'left', cursor: 'pointer', borderRadius: 'var(--radius-sm)' }}
            onMouseEnter={(e) => e.currentTarget.style.background = 'var(--bg-secondary)'}
            onMouseLeave={(e) => e.currentTarget.style.background = 'none'}
            onClick={() => { if (ctxItem) toggleEnabled(ctxItem); setContextMenu(null); }}
            disabled={!ctxItem}>
            {ctxItem?.enabled ? t('common.disable') : t('common.enable')}
          </button>
          {subfolder === 'resourcepacks' && ctxItem?.enabled && (
            <>
              <button style={{ display: 'block', width: '100%', padding: '6px 12px', border: 'none', background: 'none', color: 'var(--text-primary)', fontSize: 'var(--font-size-sm)', textAlign: 'left', cursor: 'pointer', borderRadius: 'var(--radius-sm)' }}
                onMouseEnter={(e) => e.currentTarget.style.background = 'var(--bg-secondary)'}
                onMouseLeave={(e) => e.currentTarget.style.background = 'none'}
                onClick={() => { moveResourcePack(ctxItem, 'up'); setContextMenu(null); }}
                disabled={reordering || ctxPos <= 0}>
                <ChevronUp size={12} style={{ marginRight: 6 }} /> {t('manager.move_up')}
              </button>
              <button style={{ display: 'block', width: '100%', padding: '6px 12px', border: 'none', background: 'none', color: 'var(--text-primary)', fontSize: 'var(--font-size-sm)', textAlign: 'left', cursor: 'pointer', borderRadius: 'var(--radius-sm)' }}
                onMouseEnter={(e) => e.currentTarget.style.background = 'var(--bg-secondary)'}
                onMouseLeave={(e) => e.currentTarget.style.background = 'none'}
                onClick={() => { moveResourcePack(ctxItem, 'down'); setContextMenu(null); }}
                disabled={reordering || ctxPos < 0 || ctxPos >= ctxActive.length - 1}>
                <ChevronDown size={12} style={{ marginRight: 6 }} /> {t('manager.move_down')}
              </button>
            </>
          )}
          <button style={{ display: 'block', width: '100%', padding: '6px 12px', border: 'none', background: 'none', color: 'var(--color-danger)', fontSize: 'var(--font-size-sm)', textAlign: 'left', cursor: 'pointer', borderRadius: 'var(--radius-sm)' }}
            onMouseEnter={(e) => e.currentTarget.style.background = 'var(--bg-secondary)'}
            onMouseLeave={(e) => e.currentTarget.style.background = 'none'}
            onClick={() => {
              if (ctxItem) requestRemoveOne(ctxItem.filename);
              setContextMenu(null);
            }}
            disabled={!ctxItem}>
            <Trash2 size={12} style={{ marginRight: 6 }} /> {t('common.remove')}
          </button>
        </div>
        );
      })()}

      {/* Mod list export — its own dialog, opened from the actions panel.
          The selection is read at open time and is never persisted. */}
      {contentType === 'mod' && (
        <ModListExportDialog
          open={showExport}
          onClose={() => setShowExport(false)}
          instanceName={instanceName}
          items={items}
          loading={loading}
        />
      )}

      {/* Mod update review: the shared pre-install compatibility card with the
          update context on top. The reviewed batch is published only through
          the transactional compatibility batch command. */}
      <Modal
        open={!!updateReview}
        onClose={closeUpdateReview}
        title={t('manager.update_review_title')}
        maxWidth={640}
        footer={
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 'var(--space-sm)' }}>
            <Button data-testid="update-review-cancel" variant="ghost" onClick={closeUpdateReview} disabled={applyingUpdates}>{t('common.cancel')}</Button>
            <Button data-testid="update-review-apply" onClick={() => { void applyReviewedUpdates(); }} disabled={!updateReviewCanApply || applyingUpdates}>
              {applyingUpdates ? '...' : updateReview?.scope === 'all'
                ? t('manager.update_review_confirm_many')
                : t('manager.update_review_confirm')}
            </Button>
          </div>
        }
      >
        {updateReview && <UpdateCompatibilityReview
          updates={updateReview.updates}
          compatibility={updateReview.compatibility}
          busy={updateReview.busy}
          error={updateReview.error}
          applying={applyingUpdates}
          progress={updateProgress}
          allowConfirmedConflicts={allowUpdateConflicts}
          onAllowConfirmedConflictsChange={setAllowUpdateConflicts}
        />}
      </Modal>

      {/* Update Dialog — shared modal (lg: scrim + glass sheet). Closing by
          overlay/Escape behaves like the old header ✕; the footer cancel
          stays disabled while the batch is running. */}
      <Modal
        open={!!updates && !updateReview}
        onClose={requestCloseUpdates}
        title={updates ? t('manager.updates_title', { count: updates.length.toString() }) : ''}
        maxWidth={600}
        footer={
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 'var(--space-sm)' }}>
            <Button variant="ghost" onClick={requestCloseUpdates} disabled={stoppingUpdates}>{t('common.cancel')}</Button>
            <Button data-testid="updates-apply-all" onClick={handleApplyAllUpdates} disabled={!!updateProgress}>
              {updateProgress ? '...' : t('manager.update_all', { count: (updates?.length ?? 0).toString() })}
            </Button>
          </div>
        }
      >
        <div style={{ overflowY: 'auto', marginBottom: 'var(--space-md)' }}>
          {(updates ?? []).map((u, i) => (
            <div key={i} data-testid={`update-row-${u.oldFilename}`} style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-md)', padding: '8px 12px', borderRadius: 'var(--radius-md)', background: 'var(--bg-secondary)', marginBottom: 4 }}>
              <div style={{ flex: 1, minWidth: 0 }}>
                <div style={{ fontWeight: 500, fontSize: 'var(--font-size-sm)' }}>{u.name}</div>
                <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-sm)', fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', marginTop: 2 }}>
                  <span style={{ textDecoration: 'line-through', opacity: 0.6 }}>{modVersionLabel(u.oldVersion, undefined, t('manager.version_unknown'))}</span>
                  <ArrowRight size={10} color="var(--success)" />
                  <span style={{ color: 'var(--success)', fontWeight: 500 }}>{u.newVersion}</span>
                </div>
              </div>
              <Button data-testid={`update-apply-${u.oldFilename}`} size="sm" onClick={() => handleApplyUpdate(u)} disabled={downloadingMods.has(u.filename)} style={{ flexShrink: 0 }}>
                {downloadingMods.has(u.filename) ? '...' : t('common.update')}
              </Button>
            </div>
          ))}
        </div>
        {updateProgress && (
          <div style={{ marginBottom: 'var(--space-md)' }}>
            <div style={{ display: 'flex', justifyContent: 'space-between', fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', marginBottom: 4 }}>
              <span>
                {stoppingUpdates
                  ? t('manager.updates_stopping')
                  : t('manager.updating_progress', { current: updateProgress.current.toString(), total: updateProgress.total.toString() })}
              </span>
              <span>{Math.round((updateProgress.current / updateProgress.total) * 100)}%</span>
            </div>
            <div style={{ height: 6, background: 'var(--bg-secondary)', borderRadius: 3, overflow: 'hidden' }}>
              <div style={{ height: '100%', width: `${(updateProgress.current / updateProgress.total) * 100}%`, background: 'var(--primary)', borderRadius: 3, transition: 'width 0.3s ease' }} />
            </div>
          </div>
        )}
      </Modal>

      <ConfirmDialog
        open={confirmCloseUpdates}
        title={t('manager.close_updates_title')}
        description={t('manager.close_updates_desc')}
        confirmLabel={t('manager.close_updates_confirm')}
        variant="primary"
        onConfirm={confirmAbortUpdates}
        onCancel={() => setConfirmCloseUpdates(false)}
      />

      <ConfirmDialog
        open={removeTargets !== null}
        title={t('manager.remove_confirm_title')}
        description={t('manager.remove_confirm_desc', {
          count: String(removeTargets?.length ?? 0),
        })}
        confirmLabel={t('common.remove')}
        variant="danger"
        busy={removing}
        onConfirm={confirmRemove}
        onCancel={() => { if (!removing) setRemoveTargets(null); }}
      />

      {/* Local import: a name conflict is never resolved silently. */}
      <Modal
        open={!!conflictPrompt}
        onClose={() => { if (!importBusy) dismissImportPrompt(); }}
        title={t('manager.local_conflict_title')}
        maxWidth={520}
        footer={
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 'var(--space-sm)' }}>
            <Button variant="ghost" onClick={dismissImportPrompt} disabled={importBusy}>{t('common.cancel')}</Button>
            <Button variant="ghost" onClick={() => resolveImportPrompt('keepBoth')} disabled={importBusy}>
              {t('manager.local_conflict_keep_both')}
            </Button>
            <Button onClick={() => resolveImportPrompt('replace')} disabled={importBusy}>
              {t('manager.local_conflict_replace')}
            </Button>
          </div>
        }
      >
        {conflictPrompt && (
          <div style={{ fontSize: 'var(--font-size-sm)', lineHeight: 1.5 }}>
            {t('manager.local_conflict_body', {
              name: conflictPrompt.result.conflictWith ?? conflictPrompt.result.filename,
            })}
          </div>
        )}
      </Modal>

      {/* Local import: same content under a different name. */}
      <Modal
        open={!!duplicatePrompt}
        onClose={() => { if (!importBusy) dismissImportPrompt(); }}
        title={t('manager.local_duplicate_title')}
        maxWidth={520}
        footer={
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 'var(--space-sm)' }}>
            <Button variant="ghost" onClick={dismissImportPrompt} disabled={importBusy}>{t('common.cancel')}</Button>
            <Button onClick={() => resolveImportPrompt('keepBoth')} disabled={importBusy}>
              {t('manager.local_duplicate_install')}
            </Button>
          </div>
        }
      >
        {duplicatePrompt && (
          <div style={{ fontSize: 'var(--font-size-sm)', lineHeight: 1.5 }}>
            {t('manager.local_duplicate_body', {
              name: duplicatePrompt.result.duplicateOf ?? duplicatePrompt.result.filename,
            })}
          </div>
        )}
      </Modal>

      {/* Resource pack installed but absent from options.txt. */}
      <Modal
        open={!!activationPrompt}
        onClose={() => { if (!importBusy) dismissImportPrompt(); }}
        title={t('manager.local_activation_title')}
        maxWidth={520}
        footer={
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 'var(--space-sm)' }}>
            <Button variant="ghost" onClick={dismissImportPrompt} disabled={importBusy}>{t('manager.local_activation_later')}</Button>
            <Button onClick={() => resolveImportPrompt('enable')} disabled={importBusy}>{t('common.enable')}</Button>
          </div>
        }
      >
        {activationPrompt && (
          <div style={{ fontSize: 'var(--font-size-sm)', lineHeight: 1.5 }}>
            <div>{t('manager.local_activation_body', { name: activationPrompt.name })}</div>
            {isGameRunning && (
              <div style={{ marginTop: 8, color: 'var(--text-tertiary)' }}>{t('manager.local_reload_hint')}</div>
            )}
          </div>
        )}
      </Modal>

      {/* Provenance: facts only. A matching hash is integrity, not a safety
          verdict, and provider signatures are not invented when absent. */}
      <Modal
        open={provenanceOpen}
        onClose={() => setProvenanceOpen(false)}
        title={t('manager.provenance_title')}
        maxWidth={640}
        footer={
          <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
            <Button variant="ghost" onClick={() => setProvenanceOpen(false)}>{t('common.close')}</Button>
          </div>
        }
      >
        {provenanceLoading ? (
          <div style={{ color: 'var(--text-secondary)' }}>{t('common.loading')}</div>
        ) : provenanceError ? (
          <div style={{ color: 'var(--color-danger)' }}>{t('manager.provenance_error', { error: provenanceError })}</div>
        ) : provenance ? (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6, fontSize: 'var(--font-size-sm)', lineHeight: 1.5 }}>
            <div><strong>{t('manager.provenance_source')}</strong> {t(`manager.provenance_provider_${provenance.provider}` as any)}</div>
            {provenance.project_name && (
              <div><strong>{t('manager.provenance_project')}</strong> {provenance.project_name}{provenance.project_id ? ` · ${provenance.project_id}` : ''}</div>
            )}
            {provenanceAuthors.length > 0 && (
              <div><strong>{t('manager.provenance_authors')}</strong> {provenanceAuthors.join(', ')}</div>
            )}
            {provenance.version_number && (
              <div><strong>{t('manager.provenance_version')}</strong> {provenance.version_number}{provenance.version_id ? ` · ${provenance.version_id}` : ''}</div>
            )}
            {provenance.file_id && (
              <div><strong>{t('manager.provenance_file_id')}</strong> {provenance.file_id}</div>
            )}
            {provenance.source_url && (
              <div>
                <strong>{t('manager.provenance_source_url')}</strong>{' '}
                <button
                  type="button"
                  className="btn btn--ghost btn--sm"
                  style={{ padding: 0, verticalAlign: 'baseline' }}
                  onClick={() => { void openUrl(provenance.source_url!).catch(() => {}); }}
                >
                  {provenance.source_url}
                </button>
              </div>
            )}
            <div><strong>{t('manager.provenance_integrity')}</strong> {t(`manager.provenance_integrity_${provenance.integrity}` as any)}</div>
            <div><strong>{t('manager.provenance_publisher')}</strong> {t(`manager.provenance_publisher_${provenance.publisher}` as any)}</div>
            <div><strong>{t('manager.provenance_safety')}</strong> {t('manager.provenance_safety_unknown')}</div>
            <div style={{ marginTop: 4, display: 'flex', flexDirection: 'column', gap: 2, color: 'var(--text-tertiary)', fontSize: 'var(--font-size-xs)' }}>
              {provenance.notes.map((note) => (
                <div key={note}>{t(`manager.provenance_note_${note}` as any)}</div>
              ))}
            </div>
          </div>
        ) : null}
      </Modal>
    </div>
  );
}



// Memoized: the parent (InstanceDetail) re-renders on every menu/tab click;
// without memo the whole ~250-row mod table re-rendered each time.
export const ContentManager = memo(ContentManagerImpl);

