import { useT } from '../../lib/i18n';
import type { CandidateMetadataWarning, InstallCompatibility } from '../../lib/installCompatibilityContract';

interface Props {
  report: InstallCompatibility['report'];
  candidateMetadataWarnings: CandidateMetadataWarning[];
  allowConfirmedConflicts: boolean;
  onAllowConfirmedConflictsChange: (allow: boolean) => void;
}

export function InstallCompatibilityResults({
  report,
  candidateMetadataWarnings,
  allowConfirmedConflicts,
  onAllowConfirmedConflictsChange,
}: Props) {
  const t = useT();
  const { findings } = report;
  const confirmedCount = findings.filter((item) => item.status === 'confirmed').length;
  const potentialCount = findings.filter((item) => item.status === 'potential').length;
  const unknownCount = findings.filter((item) => item.status === 'unknown').length;

  return <>
    <p>{t('content.install_compat_summary', {
      confirmed: String(confirmedCount), potential: String(potentialCount), unknown: String(unknownCount),
    })}</p>
    <details>
      <summary>{t('content.install_compat_details', { count: String(findings.length) })}</summary>
      {findings.length === 0 && report.complete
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
      {!report.complete && <p role="status">{t('content.install_compat_incomplete')}</p>}
      {candidateMetadataWarnings.length > 0 && (
        <ul className="content-compatibility-review__metadata-warnings">
          {candidateMetadataWarnings.map((warning, index) => (
            <li key={`${warning.candidateName}-${index}`}>
              <strong>{warning.candidateName}:</strong>{' '}
              {t(`content.install_compat_metadata_${warning.issue}`)}
            </li>
          ))}
        </ul>
      )}
    </details>
    {confirmedCount > 0 && <label style={{ display: 'flex', alignItems: 'flex-start', gap: 8, marginTop: 'var(--space-sm)' }}>
      <input
        type="checkbox"
        checked={allowConfirmedConflicts}
        onChange={(event) => onAllowConfirmedConflictsChange(event.target.checked)}
      />
      <span>{t('content.install_compat_override')}</span>
    </label>}
  </>;
}
