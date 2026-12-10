import { AlertTriangle, CheckCircle2 } from 'lucide-react';
import { useT } from '../../lib/i18n';

export interface PackRepairReportData {
  checked: number;
  restored: number;
  skipped: number;
  failed: string[];
  unavailable?: string[];
}

/**
 * Result of Restore Missing. Kept inside the dialog (not only as a toast) so
 * unavailable files stay visible even when warning notifications are disabled.
 */
export function PackRepairReportView({ report }: { report: PackRepairReportData }) {
  const t = useT();
  const unavailable = report.unavailable ?? [];
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 'var(--font-size-sm)' }}>
      {report.failed.length > 0 ? (
        <div style={{ display: 'flex', alignItems: 'flex-start', gap: 'var(--space-sm)', color: 'var(--color-danger)' }}>
          <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 1 }} />
          <span>
            {t('pack.repair_partial', {
              restored: report.restored,
              checked: report.checked,
              files: report.failed.join(', '),
            })}
          </span>
        </div>
      ) : unavailable.length > 0 ? (
        <div style={{ display: 'flex', alignItems: 'flex-start', gap: 'var(--space-sm)', color: 'var(--warning)' }}>
          <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 1 }} />
          <span>
            {t('pack.repair_partial_unavailable', {
              restored: report.restored,
              checked: report.checked,
              files: unavailable.join(', '),
            })}
          </span>
        </div>
      ) : (
        <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-sm)', color: 'var(--success)' }}>
          <CheckCircle2 size={15} />
          <span>
            {t('pack.repair_success', {
              restored: report.restored,
              checked: report.checked,
            })}
          </span>
        </div>
      )}
      {report.failed.length > 0 && unavailable.length > 0 && (
        <div style={{ display: 'flex', alignItems: 'flex-start', gap: 'var(--space-sm)', color: 'var(--warning)' }}>
          <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 1 }} />
          <span>
            {t('pack.repair_unavailable', {
              files: unavailable.join(', '),
            })}
          </span>
        </div>
      )}
    </div>
  );
}
