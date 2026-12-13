import { ArrowRight } from 'lucide-react';
import type { InstallCompatibility } from '../../lib/installCompatibilityContract';
import { useT } from '../../lib/i18n';
import type { UpdateInfo } from '../../stores/updateCheckStore';
import { InstallCompatibilityResults } from './InstallCompatibilityResults';
import { SnakeSpinner } from '../ui/SnakeSpinner';

export interface UpdateCompatibilityReviewProps {
  updates: readonly UpdateInfo[];
  compatibility: InstallCompatibility | null;
  busy: boolean;
  error: string | null;
  applying: boolean;
  progress: { current: number; total: number } | null;
  allowConfirmedConflicts: boolean;
  onAllowConfirmedConflictsChange: (allow: boolean) => void;
}

/**
 * Update context around the shared pre-install compatibility card. The card
 * itself is reused unchanged; this header explains which installed versions are
 * being replaced and by what, and the explicit `update` context makes the
 * details dialog distinguish the current and new versions.
 */
export function UpdateCompatibilityReview({
  updates,
  compatibility,
  busy,
  error,
  applying,
  progress,
  allowConfirmedConflicts,
  onAllowConfirmedConflictsChange,
}: UpdateCompatibilityReviewProps) {
  const t = useT();
  const single = updates.length === 1;

  return <div className="content-update-review" data-testid="update-review">
    <div className="content-update-review__context">
      <div className="content-update-review__heading">
        {single
          ? t('manager.update_review_heading_one', { name: updates[0]?.name ?? '' })
          : t('manager.update_review_heading_many', { count: updates.length.toString() })}
      </div>
      <p className="content-update-review__hint">{t('manager.update_review_hint')}</p>
      <ul className="content-update-review__versions" role="list">
        {updates.map((update) => <li key={`${update.oldFilename}:${update.versionId}`} className="content-update-review__version">
          {!single && <span className="content-update-review__name">{update.name}</span>}
          <span className="content-update-review__old">{update.oldVersion || t('manager.version_unknown')}</span>
          <ArrowRight size={11} aria-hidden="true" />
          <span className="content-update-review__new">{update.newVersion}</span>
        </li>)}
      </ul>
    </div>

    <div className="content-compatibility-review__live-region" aria-live="polite" aria-label={t('manager.update_review_title')}>
      {busy && <div className="content-compatibility-review__loading">
        <SnakeSpinner size={16} />
        <span>{t('content.install_compat_checking')}</span>
      </div>}
      {error && <p className="content-compatibility-review__error" role="alert">
        {t('content.install_compat_error', { error })}
      </p>}
      {compatibility && <InstallCompatibilityResults
        preInstallComplete={compatibility.preInstallComplete}
        preInstallFindings={compatibility.preInstallFindings}
        candidateMetadataWarnings={compatibility.candidateMetadataWarnings}
        allowConfirmedConflicts={allowConfirmedConflicts}
        onAllowConfirmedConflictsChange={onAllowConfirmedConflictsChange}
        context="update"
        updates={updates.map((update) => ({
          name: update.name,
          oldVersion: update.oldVersion,
          newVersion: update.newVersion,
        }))}
      />}
    </div>

    {applying && progress && (
      <div className="content-update-review__progress">
        <div className="content-update-review__progress-label">
          <span>{t('manager.updating_progress', {
            current: progress.current.toString(),
            total: progress.total.toString(),
          })}</span>
          <span>{Math.round((progress.current / progress.total) * 100)}%</span>
        </div>
        <div className="content-update-review__progress-track">
          <div
            className="content-update-review__progress-bar"
            style={{ width: `${(progress.current / progress.total) * 100}%` }}
          />
        </div>
      </div>
    )}
  </div>;
}
