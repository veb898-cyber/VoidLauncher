import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';
import { AlertTriangle, HelpCircle, ShieldAlert } from 'lucide-react';
import { useT, type MessageKey } from '../../lib/i18n';
import { Button } from '../ui/Button';

type FreeTypeStatus = 'vulnerable' | 'no_known_advisory' | 'unknown' | 'not_used';
type FreeTypeIntegrity =
  | 'verified'
  | 'not_installed'
  | 'mismatch'
  | 'error'
  | 'not_applicable';

interface FreeTypeAdvisory {
  id: string;
  fixed_version: string;
  url: string;
}

interface FreeTypeReport {
  status: FreeTypeStatus;
  freetype_version: string | null;
  lwjgl_version: string | null;
  library_name: string | null;
  integrity: FreeTypeIntegrity;
  integrity_detail: string | null;
  advisories: FreeTypeAdvisory[];
  recommendation: 'update_minecraft_or_avoid_server_packs' | 'none';
  mapping_source: string | null;
  source_url: string | null;
  reason: string | null;
}

interface Props {
  instanceName: string;
}

function advisoryKey(id: string): MessageKey {
  return `instance_security.${id.toLowerCase().replace(/-/g, '_')}` as MessageKey;
}

/**
 * Read-only FreeType advisory banner. It never claims that a SHA-1 match means
 * the library is safe: integrity and vulnerability status are separate lines.
 */
export function InstanceSecurityBanner({ instanceName }: Props) {
  const t = useT();
  const [report, setReport] = useState<FreeTypeReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setReport(null);
    setError(null);
    void (async () => {
      try {
        const next = await invoke<FreeTypeReport>('cmd_check_instance_freetype_security', {
          instanceName,
        });
        if (!cancelled) setReport(next);
      } catch (e: any) {
        if (!cancelled) setError(String(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [instanceName]);

  if (error) {
    return (
      <div
        role="status"
        style={{
          margin: 'var(--space-sm) var(--space-2xl) 0',
          padding: 'var(--space-sm) var(--space-lg)',
          border: '1px solid var(--surface-border)',
          borderLeft: '3px solid var(--color-danger)',
          borderRadius: 'var(--radius-md)',
          display: 'flex',
          alignItems: 'flex-start',
          gap: 'var(--space-sm)',
          fontSize: 'var(--font-size-sm)',
          color: 'var(--text-secondary)',
        }}
      >
        <ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 1, color: 'var(--color-danger)' }} />
        <div>
          <div style={{ fontWeight: 600 }}>{t('instance_security.freetype_error_title')}</div>
          <div>{t('instance_security.freetype_error_detail', { error })}</div>
        </div>
      </div>
    );
  }

  if (!report || report.status === 'not_used') {
    return null;
  }

  if (report.status === 'no_known_advisory') {
    return (
      <div
        role="status"
        style={{
          margin: 'var(--space-sm) var(--space-2xl) 0',
          padding: 'var(--space-sm) var(--space-lg)',
          border: '1px solid var(--surface-border)',
          borderLeft: '3px solid var(--text-tertiary)',
          borderRadius: 'var(--radius-md)',
          display: 'flex',
          alignItems: 'flex-start',
          gap: 'var(--space-sm)',
          fontSize: 'var(--font-size-sm)',
          color: 'var(--text-secondary)',
        }}
      >
        <HelpCircle size={16} style={{ flexShrink: 0, marginTop: 1, color: 'var(--text-tertiary)' }} />
        <div>
          <div style={{ fontWeight: 600 }}>{t('instance_security.freetype_no_known_title')}</div>
          <div>
            {t('instance_security.freetype_no_known_detail', {
              freetype: report.freetype_version ?? '?',
              lwjgl: report.lwjgl_version ?? '?',
            })}
          </div>
          <div style={{ marginTop: 2, color: 'var(--text-tertiary)', fontSize: 'var(--font-size-xs)' }}>
            {t(`instance_security.freetype_integrity_${report.integrity}` as MessageKey)}
          </div>
        </div>
      </div>
    );
  }

  if (report.status === 'unknown') {
    return (
      <div
        role="status"
        style={{
          margin: 'var(--space-sm) var(--space-2xl) 0',
          padding: 'var(--space-sm) var(--space-lg)',
          border: '1px solid var(--surface-border)',
          borderLeft: '3px solid var(--text-tertiary)',
          borderRadius: 'var(--radius-md)',
          display: 'flex',
          alignItems: 'flex-start',
          gap: 'var(--space-sm)',
          fontSize: 'var(--font-size-sm)',
          color: 'var(--text-secondary)',
        }}
      >
        <HelpCircle size={16} style={{ flexShrink: 0, marginTop: 1, color: 'var(--text-tertiary)' }} />
        <div>
          <div style={{ fontWeight: 600 }}>{t('instance_security.freetype_unknown_title')}</div>
          <div>{t('instance_security.freetype_unknown_detail')}</div>
        </div>
      </div>
    );
  }

  const detailsUrl = report.advisories[0]?.url ?? report.source_url;
  const advisoryLabel = report.advisories
    .map((advisory) => advisory.id)
    .join(', ');
  const fixedVersions = report.advisories
    .map((advisory) => advisory.fixed_version)
    .sort();
  const fixedVersion = fixedVersions[fixedVersions.length - 1];

  return (
    <div
      role="status"
      style={{
        margin: 'var(--space-sm) var(--space-2xl) 0',
        padding: 'var(--space-sm) var(--space-lg)',
        border: '1px solid var(--surface-border)',
        borderLeft: '3px solid var(--color-warning)',
        borderRadius: 'var(--radius-md)',
        display: 'flex',
        alignItems: 'flex-start',
        gap: 'var(--space-sm)',
        fontSize: 'var(--font-size-sm)',
        color: 'var(--text-secondary)',
      }}
    >
      <AlertTriangle size={16} style={{ flexShrink: 0, marginTop: 1, color: 'var(--color-warning)' }} />
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ fontWeight: 600, color: 'var(--text-primary)' }}>
          {t('instance_security.freetype_vulnerable_title')}
        </div>
        <div style={{ marginTop: 2 }}>
          {t('instance_security.freetype_vulnerable_detail', {
            freetype: report.freetype_version ?? '?',
            lwjgl: report.lwjgl_version ?? '?',
            advisories: advisoryLabel,
          })}
        </div>
        {report.advisories.map((advisory) => (
          <div key={advisory.id} style={{ marginTop: 2, color: 'var(--text-tertiary)' }}>
            {t(advisoryKey(advisory.id))}
          </div>
        ))}
        <div style={{ marginTop: 2 }}>
          {t('instance_security.freetype_recommendation', {
            fixed: fixedVersion ?? '?',
          })}
        </div>
        <div style={{ marginTop: 2, color: 'var(--text-tertiary)', fontSize: 'var(--font-size-xs)' }}>
          {t(`instance_security.freetype_integrity_${report.integrity}` as MessageKey)}
        </div>
        {detailsUrl && (
          <Button
            size="sm"
            variant="ghost"
            style={{ marginTop: 'var(--space-xs)', paddingLeft: 0 }}
            onClick={() => {
              void openUrl(detailsUrl).catch(() => {});
            }}
          >
            {t('instance_security.freetype_details')}
          </Button>
        )}
      </div>
    </div>
  );
}
