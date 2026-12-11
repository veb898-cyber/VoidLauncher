import { useEffect, useId, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';
import { ChevronDown, ChevronUp, ShieldAlert } from 'lucide-react';
import { useT, type MessageKey } from '../../lib/i18n';
import {
  advisoryAffectedVersionsKey,
  advisoryDescriptionKey,
  advisoryUrls,
  freeTypeNoticeKind,
  latestFixedVersion,
  type FreeTypeReport,
} from '../../lib/freeTypeSecurity';
import { Button } from '../ui/Button';

interface Props {
  instanceName: string;
}

function detailRow(label: string, value: string) {
  return (
    <>
      <dt style={{ color: 'var(--text-tertiary)' }}>{label}</dt>
      <dd style={{ margin: 0, minWidth: 0, overflowWrap: 'anywhere' }}>{value}</dd>
    </>
  );
}

/**
 * Read-only FreeType advisory notice.
 *
 * The instance page is intentionally quiet: only a confirmed advisory (or a
 * real local hash mismatch) gets a visible banner. Unlisted versions and
 * unreadable metadata stay in the backend report for diagnostics, not in the
 * user's face, and are never presented as either safe or unsafe.
 */
export function InstanceSecurityBanner({ instanceName }: Props) {
  const t = useT();
  const detailsId = useId();
  const [report, setReport] = useState<FreeTypeReport | null>(null);
  const [expanded, setExpanded] = useState(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setReport(null);
    setFailed(false);
    setExpanded(false);
    void (async () => {
      try {
        const next = await invoke<FreeTypeReport>('cmd_check_instance_freetype_security', {
          instanceName,
        });
        if (!cancelled) setReport(next);
      } catch {
        // A failed check is a diagnostic state, not a vulnerability. The
        // backend retains the reason; the normal instance page stays quiet.
        if (!cancelled) setFailed(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [instanceName]);

  if (failed || !report) return null;
  const kind = freeTypeNoticeKind(report);
  if (!kind) return null;

  const vulnerable = kind === 'vulnerability';
  const title = t(
    vulnerable
      ? 'instance_security.freetype_warning_title'
      : 'instance_security.freetype_integrity_warning_title',
  );
  const description = vulnerable
    ? t('instance_security.freetype_warning_detail')
    : t('instance_security.freetype_integrity_warning_detail');
  const library = report.library_name
    ? `${report.library_name}${report.lwjgl_version ? ` · LWJGL ${report.lwjgl_version}` : ''}`
    : 'FreeType';
  const fixedVersion = latestFixedVersion(report);
  const urls = advisoryUrls(report);

  return (
    <div
      role="status"
      aria-live="polite"
      style={{
        margin: 'var(--space-sm) var(--space-2xl) 0',
        padding: 'var(--space-sm) var(--space-lg)',
        border: '1px solid var(--surface-border)',
        borderLeft: `3px solid ${vulnerable ? 'var(--color-warning)' : 'var(--color-danger)'}`,
        borderRadius: 'var(--radius-md)',
        display: 'flex',
        alignItems: 'flex-start',
        gap: 'var(--space-sm)',
        fontSize: 'var(--font-size-sm)',
        color: 'var(--text-secondary)',
      }}
    >
      <ShieldAlert
        size={16}
        aria-hidden
        style={{
          flexShrink: 0,
          marginTop: 1,
          color: vulnerable ? 'var(--color-warning)' : 'var(--color-danger)',
        }}
      />
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ fontWeight: 600, color: 'var(--text-primary)' }}>{title}</div>
        <div style={{ marginTop: 2 }}>{description}</div>

        <Button
          size="sm"
          variant="ghost"
          style={{ marginTop: 'var(--space-xs)', paddingLeft: 0 }}
          aria-expanded={expanded}
          aria-controls={detailsId}
          onClick={() => setExpanded((value) => !value)}
        >
          {expanded ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
          {t(expanded ? 'instance_security.freetype_details_hide' : 'instance_security.freetype_details_show')}
        </Button>

        {expanded && (
          <div
            id={detailsId}
            style={{
              marginTop: 'var(--space-sm)',
              paddingTop: 'var(--space-sm)',
              borderTop: '1px solid var(--surface-border)',
              display: 'flex',
              flexDirection: 'column',
              gap: 'var(--space-sm)',
              minWidth: 0,
            }}
          >
            <dl
              style={{
                display: 'grid',
                gridTemplateColumns: 'max-content minmax(0, 1fr)',
                gap: '2px var(--space-md)',
                margin: 0,
                fontSize: 'var(--font-size-xs)',
              }}
            >
              {detailRow(t('instance_security.freetype_library_label'), library)}
              {detailRow(
                t('instance_security.freetype_detected_version_label'),
                report.freetype_version ?? '—',
              )}
              {detailRow(
                t('instance_security.freetype_integrity_label'),
                t(`instance_security.freetype_integrity_${report.integrity}` as MessageKey),
              )}
            </dl>

            {vulnerable && report.advisories.map((advisory) => {
              const affectedKey = advisoryAffectedVersionsKey(advisory.id);
              return (
                <div
                  key={advisory.id}
                  style={{
                    display: 'flex',
                    flexDirection: 'column',
                    gap: 2,
                    fontSize: 'var(--font-size-xs)',
                  }}
                >
                  <div style={{ fontWeight: 600, color: 'var(--text-primary)' }}>{advisory.id}</div>
                  <div>{t(advisoryDescriptionKey(advisory.id))}</div>
                  <div>
                    <strong>{t('instance_security.freetype_affected_versions_label')}</strong>{' '}
                    {affectedKey ? t(affectedKey) : advisory.affected_versions}
                  </div>
                  <div>
                    <strong>{t('instance_security.freetype_fixed_version_label')}</strong>{' '}
                    {advisory.fixed_version}
                  </div>
                  {advisory.url && (
                    <button
                      type="button"
                      className="btn btn--ghost btn--sm"
                      style={{ padding: 0, alignSelf: 'flex-start' }}
                      onClick={() => { void openUrl(advisory.url).catch(() => {}); }}
                    >
                      {t('instance_security.freetype_official_advisory')}
                    </button>
                  )}
                </div>
              );
            })}

            {vulnerable && fixedVersion && (
              <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-secondary)' }}>
                {t('instance_security.freetype_fix_recommendation', { fixed: fixedVersion })}
              </div>
            )}

            {report.library_name && (
              <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)' }}>
                {t('instance_security.freetype_technical_label')}: {report.library_name}
                {report.lwjgl_version ? ` · LWJGL ${report.lwjgl_version}` : ''}
              </div>
            )}

            {report.integrity_detail && (
              <div style={{ fontSize: 'var(--font-size-xs)', color: 'var(--text-tertiary)' }}>
                {report.integrity_detail}
              </div>
            )}

            {urls.length > 0 && !vulnerable && (
              <div style={{ display: 'flex', flexWrap: 'wrap', gap: 'var(--space-sm)' }}>
                {urls.map((url) => (
                  <button
                    key={url}
                    type="button"
                    className="btn btn--ghost btn--sm"
                    style={{ padding: 0 }}
                    onClick={() => { void openUrl(url).catch(() => {}); }}
                  >
                    {t('instance_security.freetype_source_link')}
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
