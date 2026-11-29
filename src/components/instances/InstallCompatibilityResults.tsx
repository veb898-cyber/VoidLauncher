import { AlertTriangle, CheckCircle2, HelpCircle } from 'lucide-react';
import { useT } from '../../lib/i18n';
import type {
  CandidateMetadataWarning,
  InstallCompatibility,
  InstallCompatibilityFinding,
} from '../../lib/installCompatibilityContract';

interface Props {
  report: InstallCompatibility['report'];
  candidateMetadataWarnings: CandidateMetadataWarning[];
  allowConfirmedConflicts: boolean;
  onAllowConfirmedConflictsChange: (allow: boolean) => void;
}

type ReviewStatus = 'confirmed' | 'potential' | 'incomplete' | 'clear';

interface FindingGroup {
  status: InstallCompatibilityFinding['status'];
  explanation: string;
  relatedFiles: Map<string, string[]>;
}

function explainFinding(finding: InstallCompatibilityFinding, t: ReturnType<typeof useT>): string {
  if (finding.code === 'loader_mismatch') return t('content.install_compat_reason_loader_mismatch');
  if (finding.code === 'incompatibility_unverified') return t('content.install_compat_reason_unverified_range');

  let explanation = finding.explanation;
  for (const modId of finding.affectedModIds) {
    if (modId) explanation = explanation.split(modId).join(t('content.install_compat_mod_reference'));
  }
  return explanation.replace(/`[^`]*`/g, t('content.install_compat_mod_reference'));
}

function groupFindings(findings: InstallCompatibilityFinding[], t: ReturnType<typeof useT>): FindingGroup[] {
  const groups = new Map<string, FindingGroup>();
  for (const finding of findings) {
    const explanation = explainFinding(finding, t);
    const key = `${finding.status}\u0000${explanation}`;
    let group = groups.get(key);
    if (!group) {
      group = { status: finding.status, explanation, relatedFiles: new Map() };
      groups.set(key, group);
    }

    const relatedFiles = [...new Set(finding.affectedFiles.filter(Boolean))].sort();
    const filesKey = relatedFiles.join('\u0000');
    if (!group.relatedFiles.has(filesKey)) group.relatedFiles.set(filesKey, relatedFiles);
  }
  return [...groups.values()];
}

function getReviewStatus(
  report: InstallCompatibility['report'],
  candidateMetadataWarnings: CandidateMetadataWarning[],
): ReviewStatus {
  if (report.findings.some((finding) => finding.status === 'confirmed')) return 'confirmed';
  if (report.findings.some((finding) => finding.status === 'potential')) return 'potential';
  if (
    !report.complete
    || candidateMetadataWarnings.length > 0
    || report.findings.some((finding) => finding.status === 'unknown')
  ) return 'incomplete';
  return 'clear';
}

export function InstallCompatibilityResults({
  report,
  candidateMetadataWarnings,
  allowConfirmedConflicts,
  onAllowConfirmedConflictsChange,
}: Props) {
  const t = useT();
  const status = getReviewStatus(report, candidateMetadataWarnings);
  const findings = groupFindings(report.findings, t);
  const statusText = t(`content.install_compat_status_${status}`);
  const statusDescription = t(`content.install_compat_description_${status}`);
  const StatusIcon = status === 'confirmed'
    ? AlertTriangle
    : status === 'clear' ? CheckCircle2 : HelpCircle;

  const statusGroups: InstallCompatibilityFinding['status'][] = ['confirmed', 'potential', 'unknown'];
  const groups = statusGroups.flatMap((findingStatus) => {
    const matches = findings.filter((group) => group.status === findingStatus);
    return matches.length > 0 ? [{ status: findingStatus, findings: matches }] : [];
  });
  const hasDetails = groups.length > 0 || candidateMetadataWarnings.length > 0;

  return <section className="content-compatibility-review" data-status={status} aria-label={statusText}>
    <div className="content-compatibility-review__status" role="status">
      <StatusIcon className="content-compatibility-review__status-icon" size={17} aria-hidden="true" />
      <div>
        <strong className="content-compatibility-review__status-title">{statusText}</strong>
        <p className="content-compatibility-review__status-description">{statusDescription}</p>
      </div>
    </div>

    {hasDetails && <details className="content-compatibility-review__details">
      <summary>{t('content.install_compat_details')}</summary>
      <div className="content-compatibility-review__detail-list">
        {groups.map((group) => <section key={group.status} className="content-compatibility-review__group">
          <h4>{t(`content.install_compat_group_${group.status}`)}</h4>
          {group.findings.map((finding, index) => <article
            key={`${group.status}-${index}`}
            className="content-compatibility-review__finding"
          >
            <p>{finding.explanation || t('content.install_compat_general_finding')}</p>
            {[...finding.relatedFiles.values()].filter((files) => files.length > 0).map((files) => (
              <p className="content-compatibility-review__related-mods" key={files.join('\u0000')}>
                <span>{t('content.install_compat_affected_mods')}</span>{' '}
                {files.length === 2 ? files.join(' ↔ ') : files.join(' · ')}
              </p>
            ))}
          </article>)}
        </section>)}

        {candidateMetadataWarnings.length > 0 && <section className="content-compatibility-review__group">
          <h4>{t('content.install_compat_unverified_candidates')}</h4>
          <ul className="content-compatibility-review__metadata-warnings">
            {candidateMetadataWarnings.map((warning, index) => (
              <li key={`${warning.candidateName}-${index}`}>
                <strong>{warning.candidateName}:</strong>{' '}
                {t(`content.install_compat_metadata_${warning.issue}`)}
              </li>
            ))}
          </ul>
        </section>}
      </div>
    </details>}

    {status === 'confirmed' && <label className="content-compatibility-review__override">
      <input
        type="checkbox"
        checked={allowConfirmedConflicts}
        onChange={(event) => onAllowConfirmedConflictsChange(event.target.checked)}
      />
      <span>{t('content.install_compat_override')}</span>
    </label>}
  </section>;
}
