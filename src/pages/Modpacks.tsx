import { useEffect, useRef } from 'react';
import { useShallow } from 'zustand/react/shallow';
import { listen } from '@tauri-apps/api/event';
import { Search, X, Check, Download, CirclePause, CirclePlay, AlertTriangle } from 'lucide-react';
import { Button } from '../components/ui/Button';
import { SnakeSpinner } from '../components/ui/SnakeSpinner';
import { EmptyState } from '../components/ui/EmptyState';
import { ResultListSkeleton } from '../components/ui/ResultListSkeleton';
import { SlidingTabs } from '../components/ui/SlidingTabs';
import { useT } from '../lib/i18n';
import { useModpacksStore, type ModpacksTab, type MrHit, type CfHit, type AtlPack } from '../stores/modpacksStore';
import { formatBytes, formatDownloads } from '../lib/format';
import {
  fileProgressPercent,
  importProgressPercent,
} from '../lib/downloadProgress';
import { CURSEFORGE_INTEGRATION_ENABLED } from '../lib/curseforgeStatus';
import { useRemoteImage, IconShine } from '../lib/remoteImage';
import { ImportReportPanel } from '../components/import/ImportReportPanel';
import { reportHasGaps } from '../lib/importReport';

// Catalog icons go through the shared remote pipeline (useRemoteImage):
// shine while loading, letter fallback only after a failed fetch.
function RemoteIcon({ url, style, className }: { url: string; style?: React.CSSProperties; className?: string }) {
  const { src, status, onError } = useRemoteImage(url);

  if (status === 'loading') {
    return <IconShine style={style} className={className} />;
  }
  if (status !== 'ready' || !src) return null;
  return (
    <img src={src} alt="" style={style} className={className} loading="lazy"
      onError={onError} />
  );
}

/**
 * Progress lives in its own subscriber: the catalog and version list must not
 * re-render on every download chunk. The store throttles writes as well.
 */
function InstallProgressPanel({ installing, paused }: { installing: boolean; paused: boolean }) {
  const t = useT();
  const progress = useModpacksStore((s) => s.progress);
  const fileProgress = useModpacksStore((s) => s.fileProgress);

  if (!progress && !installing && !paused) return null;

  const progressLabel = (stage: string, msg: string): string => {
    if (stage === 'done') return t('modpacks.progress_done');
    if (stage === 'indexing') return t('modpacks.progress_indexing');
    if (stage === 'extracting') return t('modpacks.progress_extracting');
    if (stage === 'reading') return t('modpacks.progress_reading');
    if (stage === 'manifest') return t('modpacks.progress_manifest');
    if (stage === 'files' || stage === 'assets') {
      return t(stage === 'files' ? 'modpacks.progress_game_files' : 'modpacks.progress_assets', {
        current: String(progress?.current ?? 0),
        total: String(progress?.total ?? 0),
      });
    }
    if (stage === 'loader') {
      if (msg.startsWith('Installing ')) return t('modpacks.progress_installing', { text: msg.slice(11) });
      return msg;
    }
    if (stage === 'downloading-mods') {
      const nameMatch = msg.match(/^(Downloaded|Skipped|Failed):?\s+(.+?)(\s*\(|$)/);
      const name = nameMatch ? nameMatch[2] : '';
      const base = t('modpacks.progress_downloading_mods', {
        current: String(progress?.current ?? 0),
        total: String(progress?.total ?? 0),
      });
      return name ? `${base}: ${name}` : base;
    }
    return msg;
  };

  const fileHint = fileProgress && fileProgress.downloaded > 0 ? (
    <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', marginTop: 4 }}>
      {fileProgress.total != null && fileProgress.total > 0
        ? t('modpacks.file_progress', {
            bytes: formatBytes(fileProgress.downloaded),
            total: formatBytes(fileProgress.total),
            percent: String(Math.round(fileProgressPercent(fileProgress.downloaded, fileProgress.total) ?? 0)),
          })
        : t('modpacks.file_progress_unknown', {
            bytes: formatBytes(fileProgress.downloaded),
          })}
    </div>
  ) : null;

  const progressPercent = progress
    ? importProgressPercent(
        progress,
        progress.stage === 'files' || progress.stage === 'assets'
          ? (fileProgress?.downloaded ?? 0)
          : 0,
      )
    : null;

  return (
    <div style={{ marginTop: 'var(--space-md)' }}>
      <div style={{ display: 'flex', justifyContent: 'space-between', fontSize: 'var(--font-size-xs)', color: 'var(--text-secondary)', marginBottom: 4 }}>
        <span>{paused ? t('modpacks.paused') : (progress ? progressLabel(progress.stage, progress.message) : t('modpacks.installing'))}</span>
        <span>{progressPercent != null ? `${Math.round(progressPercent)}%` : ''}</span>
      </div>
      <div className="progress-track">
        <div className="progress-fill" style={{
          height: '100%',
          width: progressPercent != null ? `${progressPercent}%` : '100%',
          background: paused ? 'var(--text-tertiary)' : 'var(--primary)',
          transition: 'width 0.2s ease',
          animation: !paused && progressPercent == null ? 'indeterminate 1.2s ease-in-out infinite' : undefined,
        }} />
      </div>
      {!paused && fileHint}
    </div>
  );
}

export function Modpacks() {
  const t = useT();
  const store = useModpacksStore(useShallow((s) => ({
    tab: s.tab,
    query: s.query,
    mcFilter: s.mcFilter,
    loadingByTab: s.loadingByTab,
    loadingMore: s.loadingMore,
    mrResults: s.mrResults,
    cfResults: s.cfResults,
    atlPacks: s.atlPacks,
    atlFiltered: s.atlFiltered,
    selected: s.selected,
    versions: s.versions,
    loadingDetail: s.loadingDetail,
    atlDetail: s.atlDetail,
    installName: s.installName,
    nameError: s.nameError,
    installing: s.installing,
    paused: s.paused,
    installVersionId: s.installVersionId,
    installCfFileId: s.installCfFileId,
    installAtlVersion: s.installAtlVersion,
    fetchRetry: s.fetchRetry,
    installReport: s.installReport,
    retryingInstallFiles: s.retryingInstallFiles,
    switchTab: s.switchTab,
    loadInitial: s.loadInitial,
    setQuery: s.setQuery,
    setMcFilter: s.setMcFilter,
    setInstallName: s.setInstallName,
    setNameError: s.setNameError,
    search: s.search,
    loadMore: s.loadMore,
    selectMr: s.selectMr,
    selectCf: s.selectCf,
    selectAtl: s.selectAtl,
    selectAtlPack: s.selectAtlPack,
    setInstallVersionId: s.setInstallVersionId,
    setInstallCfFileId: s.setInstallCfFileId,
    setInstallAtlVersion: s.setInstallAtlVersion,
    clearSelected: s.clearSelected,
    pauseInstall: s.pauseInstall,
    resumeInstall: s.resumeInstall,
    installFromMr: s.installFromMr,
    installFromCf: s.installFromCf,
    installFromAtl: s.installFromAtl,
    retryFailedInstallFiles: s.retryFailedInstallFiles,
    dismissInstallReport: s.dismissInstallReport,
    onFetchRetry: s.onFetchRetry,
    onFileProgress: s.onFileProgress,
    onImportProgress: s.onImportProgress,
  })));
  const sentinelRef = useRef<HTMLDivElement | null>(null);

  const {
    tab, query, mcFilter, loadingByTab, loadingMore,
    mrResults, cfResults, atlPacks, atlFiltered,
    selected, versions, loadingDetail, atlDetail,
    installName, nameError, installing, paused,
    installVersionId, installCfFileId, installAtlVersion,
    fetchRetry, installReport, retryingInstallFiles,
  } = store;

  const loading = loadingByTab[tab];
  const curseforgeUnavailable = tab === 'curseforge' && !CURSEFORGE_INTEGRATION_ENABLED;

  // Listen for retry + byte-level progress events while this page exists;
  // state itself lives in the store so it survives page switches.
  useEffect(() => {
    const unsubs: (() => void)[] = [];
    let dead = false;
    const register = (p: Promise<() => void>) => {
      p.then((fn) => {
        if (dead) fn();
        else unsubs.push(fn);
      }).catch(() => {});
    };
    register(listen<any>('modpack_fetch_retry', (event) => store.onFetchRetry(event.payload)));
    register(listen<any>('modpack_file_progress', (event) => store.onFileProgress(event.payload)));
    register(listen<any>('import-progress', (event) => store.onImportProgress(event.payload)));
    return () => {
      dead = true;
      unsubs.forEach((fn) => fn());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Infinite scroll
  useEffect(() => {
    const el = sentinelRef.current;
    if (!el) return;
    const obs = new IntersectionObserver((entries) => {
      if (entries[0].isIntersecting) store.loadMore();
    }, { rootMargin: '200px' });
    obs.observe(el);
    return () => obs.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [store.loadMore, loading]);

  // ATLauncher client-side name filter
  useEffect(() => {
    if (tab !== 'atlauncher') return;
    const q = query.trim().toLowerCase();
    if (q) {
      const filtered = atlPacks.filter((p) => p.name.toLowerCase().includes(q));
      useModpacksStore.setState({ atlFiltered: filtered });
    } else if (atlFiltered !== atlPacks) {
      useModpacksStore.setState({ atlFiltered: atlPacks });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [query, tab, atlPacks]);

  // Load the initial catalog once per page mount (per tab, cached in store)
  useEffect(() => {
    if (tab === 'curseforge' && !CURSEFORGE_INTEGRATION_ENABLED) return;
    const dataReady = tab === 'atlauncher'
      ? atlPacks.length > 0
      : tab === 'curseforge'
        ? cfResults.length > 0
        : mrResults.length > 0;
    if (!dataReady && !loadingByTab[tab]) {
      store.loadInitial(tab);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tab]);

  const mcVersionsForAtl = (pack: AtlPack) => {
    const versions = pack.versions ?? [];
    const set = new Set(versions.map((v) => v.minecraft));
    return [...set];
  };

  const selectedMcVersions: string[] = versions.length > 0 && 'game_versions' in (versions[0] ?? {})
    ? [...new Set(versions.flatMap((v: any) => v.game_versions || []))]
    : [];

  // ATLauncher icons may arrive as data URLs, plain base64 or CDN URLs.
  const toIconSrc = (raw?: string | null): string | null => {
    if (!raw) return null;
    if (raw.startsWith('data:') || raw.startsWith('http')) return raw;
    return `data:image/png;base64,${raw}`;
  };

  const renderCard = (name: string, desc: string, icon: string | null, meta: string, onClick: () => void, keyId: string, isSelected: boolean) => (
    <div key={keyId} className={`modpack-card ${isSelected ? 'modpack-card--selected' : ''}`} onClick={onClick} role="button" tabIndex={0}
      onKeyDown={(e) => { if (e.key === 'Enter') onClick(); }}>
      <div className="modpack-card__icon modpack-card__icon--frame">
        <div className="modpack-card__icon-fallback-letter">{name.charAt(0).toUpperCase()}</div>
        {icon && <RemoteIcon url={icon} className="modpack-card__icon" />}
      </div>
      <div style={{ flex: 1, overflow: 'hidden' }}>
        <div style={{ fontWeight: 600, fontSize: 'var(--font-size-sm)', whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis' }}>{name}</div>
        <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-secondary)', whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis' }}>{desc}</div>
        <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', marginTop: 2 }}>{meta}</div>
      </div>
    </div>
  );

  const detailSelectedName = () => {
    if (!selected) return '';
    return 'title' in selected ? (selected as MrHit).title : 'name' in selected ? (selected as CfHit | AtlPack).name : '';
  };

  const detailSelectedDesc = () => {
    if (!selected) return '';
    if ('description' in selected) return (selected as MrHit | AtlPack).description || '';
    return (selected as CfHit).summary;
  };

  const detailSelectedIcon = () => {
    if (!selected) return null;
    if ('icon_url' in selected) return (selected as MrHit).icon_url;
    const cf = selected as CfHit;
    const cfIcon = cf.logo?.thumbnailUrl || cf.logo?.url;
    if (cfIcon) return cfIcon;
    const atl = selected as AtlPack;
    return toIconSrc(atl.icon);
  };

  const renderDetail = () => {
    if (!selected) return null;
    const typeOk = tab === 'atlauncher'
      ? 'safeName' in selected
      : tab === 'curseforge'
        ? 'downloadCount' in selected
        : 'project_id' in selected;
    if (!typeOk) return null;
    const icon = detailSelectedIcon();
    const mcOptions = tab === 'atlauncher'
      ? mcVersionsForAtl(selected as AtlPack)
      : selectedMcVersions;

    const installBtn = () => {
      if (tab === 'atlauncher') {
        return (
          <Button size="sm" loading={!paused && installing} disabled={paused ? false : (installing || !installAtlVersion)} onClick={() => paused ? store.resumeInstall() : store.installFromAtl(selected as AtlPack)}>
            {paused ? <><CirclePlay size={12} /> {t('modpacks.resume')}</> : <><Download size={12} /> {installing ? t('modpacks.installing') : t('modpacks.install_btn')}</>}
          </Button>
        );
      }
      if (tab === 'modrinth') {
        return (
          <Button size="sm" loading={!paused && installing} disabled={paused ? false : (installing || !installVersionId)} onClick={() => paused ? store.resumeInstall() : store.installFromMr()}>
            {paused ? <><CirclePlay size={12} /> {t('modpacks.resume')}</> : <><Download size={12} /> {installing ? t('modpacks.installing') : t('modpacks.install_btn')}</>}
          </Button>
        );
      }
      return (
        <Button size="sm" loading={!paused && installing} disabled={paused ? false : (installing || installCfFileId == null)} onClick={() => paused ? store.resumeInstall() : store.installFromCf(selected as CfHit)}>
          {paused ? <><CirclePlay size={12} /> {t('modpacks.resume')}</> : <><Download size={12} /> {installing ? t('modpacks.installing') : t('modpacks.install_btn')}</>}
        </Button>
      );
    };

    const retryHint = fetchRetry && loading ? (
      <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)' }}>
        {t('modpacks.retry_hint', { attempt: String(fetchRetry.attempt), total: String(fetchRetry.total) })}
      </div>
    ) : null;

    return (
      <div className="modpack-detail">
        <div style={{ display: 'flex', gap: 'var(--space-md)', marginBottom: 'var(--space-md)' }}>
          {icon && <RemoteIcon url={icon} style={{ width: 48, height: 48, borderRadius: 8, objectFit: 'cover', flexShrink: 0 }} />}
          <div style={{ flex: 1 }}>
            <h3 style={{ margin: 0, fontSize: 'var(--font-size-lg)', fontWeight: 700 }}>{detailSelectedName()}</h3>
            <p style={{ margin: 0, fontSize: 'var(--font-size-sm)', color: 'var(--text-secondary)' }}>{detailSelectedDesc()}</p>
          </div>
          <button
            type="button"
            aria-label={t('common.close')}
            onClick={() => store.clearSelected()}
            style={{
              display: 'inline-flex',
              background: 'none',
              border: 'none',
              padding: 0,
              cursor: 'pointer',
              color: 'var(--text-tertiary)',
              flexShrink: 0,
            }}
          >
            <X size={16} />
          </button>
        </div>

        {loadingDetail && (
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, color: 'var(--text-tertiary)', fontSize: 'var(--font-size-sm)' }}>
            <SnakeSpinner size={16} /> {t('modpacks.loading')}
          </div>
        )}

        {!loadingDetail && tab === 'atlauncher' && atlDetail && (
          <div>
            <div style={{ fontSize: 'var(--font-size-sm)', marginBottom: 'var(--space-sm)' }}>
              Minecraft {atlDetail.minecraft}
              {atlDetail.loader && (
                <span style={{ marginLeft: 8, fontSize: 'var(--font-size-xs)', color: 'var(--text-secondary)' }}>
                  {t('modpacks.loader', { loader: `${atlDetail.loader}${atlDetail.loaderVersion ? ' ' + atlDetail.loaderVersion : ''}` })}
                </span>
              )}
            </div>
            {atlDetail.mods.length > 0 && (
              <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', marginBottom: 'var(--space-md)' }}>
                {t('modpacks.mods_count', { count: atlDetail.mods.length.toString() })}
              </div>
            )}
          </div>
        )}

        {/* Version picker */}
        {!loadingDetail && versions.length > 0 && (
          <div style={{ marginBottom: 'var(--space-md)' }}>
            <div style={{ fontSize: 'var(--font-size-sm)', fontWeight: 600, marginBottom: 'var(--space-sm)' }}>
              {tab === 'atlauncher' ? t('modpacks.versions_for', { mc: mcFilter || '' }) : t('common.version')}
            </div>
            <div style={{ maxHeight: 220, overflowY: 'auto', borderRadius: 'var(--radius-md)', border: '1px solid var(--surface-border)' }}>
              {versions.map((v: any) => {
                const isSel = tab === 'modrinth' ? installVersionId === v.id : tab === 'curseforge' ? installCfFileId === v.id : installAtlVersion === v.version;
                return (
                  <div key={v.id ?? v.version}
                    onClick={() => {
                      if (tab === 'modrinth') { store.setInstallVersionId(v.id); }
                      else if (tab === 'curseforge') { store.setInstallCfFileId(v.id); }
                      else { store.setInstallAtlVersion(v.version); store.selectAtl(selected as AtlPack, v.version); }
                    }}
                    style={{
                      display: 'flex', alignItems: 'center', justifyContent: 'space-between',
                      padding: '8px 12px', cursor: 'pointer', fontSize: 'var(--font-size-sm)',
                      background: isSel ? 'hsla(210, 90%, 60%, 0.1)' : 'transparent',
                      borderBottom: '1px solid var(--surface-border)',
                    }}>
                    <div style={{ flex: 1, overflow: 'hidden' }}>
                      <div style={{ fontWeight: 500 }}>
                        {v.name || v.displayName || v.version}
                        {tab === 'atlauncher' && v.isRecommended && (
                          <span style={{ marginLeft: 8, fontSize: 'var(--font-size-xs)', color: 'var(--primary)' }}>{t('modpacks.recommended')}</span>
                        )}
                      </div>
                      <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)' }}>
                        {tab === 'modrinth' && <span>{(v.game_versions ?? []).join(', ')} · {v.version_number} · {formatBytes(v.files?.[0]?.size ?? 0)}</span>}
                        {tab === 'curseforge' && <span>{(v.gameVersions ?? []).join(', ')} · {new Date(v.fileDate).toLocaleDateString()} · {formatBytes(v.fileLength ?? 0)}</span>}
                        {tab === 'atlauncher' && <span>Minecraft {v.minecraft}</span>}
                      </div>
                    </div>
                    {isSel && <Check size={12} color="var(--success)" />}
                  </div>
                );
              })}
            </div>
          </div>
        )}
        {!loadingDetail && versions.length === 0 && tab !== 'atlauncher' && (
          <div style={{ fontSize: 'var(--font-size-sm)', color: 'var(--text-tertiary)', marginBottom: 'var(--space-md)' }}>{t('modpacks.no_versions')}</div>
        )}

        {/* MC version filter for CurseForge/ATLauncher */}
        {!loadingDetail && tab !== 'modrinth' && mcOptions.length > 1 && (
          <div style={{ marginBottom: 'var(--space-md)' }}>
            <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', marginBottom: 4 }}>Minecraft</div>
            <select className="input" style={{ width: '100%' }} value={mcFilter}
              onChange={(e) => {
                store.setMcFilter(e.target.value);
                store.setInstallCfFileId(null);
                store.setInstallAtlVersion('');
                if (tab === 'curseforge') {
                  if (!CURSEFORGE_INTEGRATION_ENABLED) return;
                  import('@tauri-apps/api/core').then(({ invoke }) => {
                    invoke<any>('cmd_get_curseforge_modpack_files', { modId: (selected as CfHit).id, mcVersion: e.target.value || null, loader: null })
                      .then((res) => useModpacksStore.setState({ versions: res.data || [] }))
                      .catch(() => {});
                  });
                } else if (tab === 'atlauncher') {
                  const pack = selected as AtlPack;
                  const versions = e.target.value ? pack.versions.filter((v) => v.minecraft === e.target.value) : pack.versions;
                  useModpacksStore.setState({ versions });
                }
              }}>
              <option value="">{t('common.all')}</option>
              {mcOptions.map((m) => <option key={m} value={m}>{m}</option>)}
            </select>
          </div>
        )}

        {/* Install */}
        <div style={{ display: 'flex', gap: 'var(--space-sm)', alignItems: 'center' }}>
          <input
            className={`input ${nameError ? 'input--error' : ''}`}
            placeholder={t('modpacks.name_placeholder')}
            value={installName}
            onChange={(e) => { store.setInstallName(e.target.value); if (nameError) store.setNameError(false); }}
            style={{ flex: 1, minWidth: 0 }}
            disabled={installing}
          />
          {installing && !paused && (
            <Button size="sm" variant="ghost" onClick={() => store.pauseInstall()}>
              <CirclePause size={12} /> {t('modpacks.pause')}
            </Button>
          )}
          {installBtn()}
        </div>

        <InstallProgressPanel installing={installing} paused={paused} />

        {retryHint}

        {/* A partially downloaded pack stays usable; list the missing files
            with their reasons and offer a retry instead of a success toast. */}
        {installReport && reportHasGaps(installReport) && (
          <ImportReportPanel
            report={installReport}
            instanceName={installReport.instanceName}
            retrying={retryingInstallFiles}
            onRetry={() => store.retryFailedInstallFiles()}
            onDismiss={() => store.dismissInstallReport()}
          />
        )}
      </div>
    );
  };

  return (
    <div className="page">
      <div className="page__header">
        <div>
          <h1 className="page__title">{t('modpacks.title')}</h1>
          <p className="page__subtitle">{t('modpacks.subtitle')}</p>
        </div>
      </div>

      {/* Installers: tab row with one indicator that slides between the
          buttons (owner directive: the frame must travel, not pop). */}
      <SlidingTabs<ModpacksTab>
        tabs={(['modrinth', 'curseforge', 'atlauncher'] as ModpacksTab[]).map((tb) => {
          const unavailable = tb === 'curseforge' && curseforgeUnavailable;
          return {
            id: tb,
            label: unavailable ? (
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                {t(`modpacks.tab_${tb}`)}
                <AlertTriangle size={11} aria-hidden="true" style={{ color: 'var(--warning)' }} />
              </span>
            ) : t(`modpacks.tab_${tb}`),
            title: unavailable ? t('modpacks.curseforge_unavailable') : undefined,
          };
        })}
        active={tab}
        onChange={(tb) => store.switchTab(tb)}
        ariaLabel={t('modpacks.title')}
        style={{ marginBottom: 'var(--space-md)' }}
      />

      {/* Search */}
      <div className="search-bar" style={{ marginBottom: 'var(--space-md)' }}>
        <Search size={16} style={{ color: 'var(--text-tertiary)', flexShrink: 0 }} />
        <input
          className="input input--bare"
          placeholder={t('modpacks.search_placeholder')}
          value={query}
          onChange={(e) => store.setQuery(e.target.value)}
          onKeyDown={(e) => { if (e.key === 'Enter') store.search(); }}
          style={{ paddingLeft: 4 }}
        />
        {query && (
          <button
            type="button"
            aria-label={t('common.clear')}
            onClick={() => { store.setQuery(''); store.loadInitial(tab); }}
            style={{
              display: 'inline-flex',
              background: 'none',
              border: 'none',
              padding: 0,
              cursor: 'pointer',
              color: 'var(--text-tertiary)',
            }}
          >
            <X size={14} />
          </button>
        )}
      </div>

      {curseforgeUnavailable && (
        <div style={{ padding: 'var(--space-lg)', background: 'var(--warning-dim)', borderRadius: 'var(--radius-md)', color: 'var(--text-secondary)', fontSize: 'var(--font-size-sm)' }}>
          {t('modpacks.curseforge_unavailable')}
        </div>
      )}

      <div className="modpacks-main" style={{ display: 'flex', gap: 'var(--space-lg)', height: 'calc(100vh - 260px)', minHeight: 320 }}>
        {/* Results list */}
        <div className="modpacks-results" style={{ flex: 1, overflowY: 'auto', paddingRight: 2 }}>
          {loading && (
            <div>
              <ResultListSkeleton variant="card" rows={6} />
              {fetchRetry && (
                <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)', padding: 'var(--space-sm) var(--space-md)' }}>
                  {t('modpacks.retry_hint', { attempt: String(fetchRetry.attempt), total: String(fetchRetry.total) })}
                </div>
              )}
            </div>
          )}
          {!loading && tab === 'modrinth' && mrResults.length === 0 && (
            <EmptyState icon={<Search size={28} />} title={t('modpacks.empty')} compact />
          )}
          {!loading && tab === 'curseforge' && !curseforgeUnavailable && cfResults.length === 0 && (
            <EmptyState icon={<Search size={28} />} title={t('modpacks.empty')} compact />
          )}
          {!loading && tab === 'atlauncher' && atlFiltered.length === 0 && (
            <EmptyState icon={<Search size={28} />} title={t('modpacks.empty')} compact />
          )}

          {tab === 'modrinth' && mrResults.map((h) => renderCard(
            h.title, h.description,
            h.icon_url,
            t('modpacks.downloads_count', { count: formatDownloads(h.downloads) }),
            () => store.selectMr(h),
            h.project_id,
            !!selected && 'project_id' in selected && (selected as MrHit).project_id === h.project_id,
          ))}

          {tab === 'curseforge' && cfResults.map((h) => renderCard(
            h.name, h.summary,
            h.logo?.thumbnailUrl || h.logo?.url || null,
            t('modpacks.downloads_count', { count: formatDownloads(h.downloadCount) }),
            () => store.selectCf(h),
            String(h.id),
            !!selected && 'downloadCount' in selected && (selected as CfHit).id === h.id,
          ))}

          {tab === 'atlauncher' && atlFiltered.map((p) => renderCard(
            p.name,
            p.description ?? '',
            toIconSrc(p.icon),
            (p.versions[0] ? `Minecraft ${p.versions[0].minecraft}` : ''),
            () => store.selectAtlPack(p),
            p.safeName,
            !!selected && 'safeName' in selected && (selected as AtlPack).safeName === p.safeName,
          ))}

          {loadingMore && (
            <div style={{ display: 'flex', justifyContent: 'center', padding: 'var(--space-md)' }}>
              <SnakeSpinner size={16} />
            </div>
          )}
          <div ref={sentinelRef} style={{ height: 1 }} />
        </div>

        {/* Detail panel */}
        {selected && (
          <div className="modpack-detail-panel" style={{ width: 340, flexShrink: 0, overflowY: 'auto' }}>
            {renderDetail()}
          </div>
        )}
      </div>
    </div>
  );
}