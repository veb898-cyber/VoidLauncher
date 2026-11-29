import { AlertTriangle, CheckCircle2, HelpCircle } from 'lucide-react';
import { useT } from '../../lib/i18n';
import type {
  CandidateMetadataWarning,
  InstallCompatibility,
  InstallCompatibilityFinding,
  PreInstallFinding,
  PreInstallMod,
} from '../../lib/installCompatibilityContract';

interface Props {
  report: InstallCompatibility['report'];
  preInstallFindings: PreInstallFinding[];
  candidateMetadataWarnings: CandidateMetadataWarning[];
  allowConfirmedConflicts: boolean;
  onAllowConfirmedConflictsChange: (allow: boolean) => void;
}

type ReviewStatus = 'confirmed' | 'potential' | 'incomplete' | 'clear';

function getReviewStatus(report: InstallCompatibility['report'], warnings: CandidateMetadataWarning[]): ReviewStatus {
  if (report.findings.some((finding) => finding.status === 'confirmed')) return 'confirmed';
  if (report.findings.some((finding) => finding.status === 'potential')) return 'potential';
  if (!report.complete || warnings.length > 0 || report.findings.some((finding) => finding.status === 'unknown')) return 'incomplete';
  return 'clear';
}

function groupFindings(findings: PreInstallFinding[]): PreInstallFinding[] {
  const unique = new Map<string, PreInstallFinding>();
  for (const finding of findings) {
    const key = JSON.stringify(finding);
    if (!unique.has(key)) unique.set(key, finding);
  }
  return [...unique.values()];
}

function modLabel(mod: PreInstallMod, t: ReturnType<typeof useT>): string {
  const name = mod.name || t('content.install_compat_unknown_mod');
  const versions = [...new Set(mod.versions.filter(Boolean))];
  const version = versions.length ? ` (${versions.join(', ')})` : '';
  const role = t(`content.install_compat_role_${mod.role}`);
  return `${name}${version} — ${role}`;
}

export function InstallCompatibilityResults({
  report,
  preInstallFindings,
  candidateMetadataWarnings,
  allowConfirmedConflicts,
  onAllowConfirmedConflictsChange,
}: Props) {
  const t = useT();
  const status = getReviewStatus(report, candidateMetadataWarnings);
  const statusText = t(`content.install_compat_status_${status}`);
  const statusDescription = t(`content.install_compat_description_${status}`);
  const StatusIcon = status === 'confirmed' ? AlertTriangle : status === 'clear' ? CheckCircle2 : HelpCircle;
  const visibleFindings = groupFindings(preInstallFindings);
  const statusGroups: InstallCompatibilityFinding['status'][] = ['confirmed', 'potential', 'unknown'];
  const groups = statusGroups.flatMap((findingStatus) => {
    const matches = visibleFindings.filter((finding) => finding.status === findingStatus);
    return matches.length ? [{ status: findingStatus, findings: matches }] : [];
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
          {group.findings.map((finding, index) => <article key={`${group.status}-${index}`} className="content-compatibility-review__finding">
            {finding.kind === 'missingDependency' && finding.source
              ? <p>{t('content.install_compat_missing_dependency', { source: finding.source.name })}</p>
              : finding.kind === 'dependency' && finding.status !== 'unknown' && finding.source && finding.related.length === 1
              ? <p>{t('content.install_compat_dependency_mismatch', {
                source: finding.source.name,
                target: finding.related[0].name,
                required: finding.requirement || t('content.install_compat_unknown_version'),
                installed: finding.related[0].versions.join(', ') || t('content.install_compat_unknown_version'),
              })}</p>
              : <>
                <p>{t(`content.install_compat_kind_${finding.kind}`)}</p>
                {finding.source && <p className="content-compatibility-review__related-mods">{modLabel(finding.source, t)}</p>}
                {finding.related.length > 0 && <p className="content-compatibility-review__related-mods">{finding.related.map((mod) => modLabel(mod, t)).join(' · ')}</p>}
                {finding.participants.length > 1 && <p className="content-compatibility-review__related-mods">{finding.participants.map((mod) => modLabel(mod, t)).join(' · ')}</p>}
                {finding.requirement && <p className="content-compatibility-review__related-mods">{t('content.install_compat_requirement')} {finding.requirement}</p>}
              </>}
          </article>)}
        </section>)}

        {candidateMetadataWarnings.length > 0 && <section className="content-compatibility-review__group">
          <h4>{t('content.install_compat_unverified_candidates')}</h4>
          <ul className="content-compatibility-review__metadata-warnings">
            {candidateMetadataWarnings.map((warning, index) => <li key={`${warning.candidateName}-${index}`}>
              <strong>{warning.candidateName}{warning.candidateVersion ? ` (${warning.candidateVersion})` : ''}:</strong>{' '}
              {t(`content.install_compat_metadata_${warning.issue}`)}
            </li>)}
          </ul>
        </section>}
      </div>
    </details>}

    {status === 'confirmed' && <label className="content-compatibility-review__override">
      <input type="checkbox" checked={allowConfirmedConflicts} onChange={(event) => onAllowConfirmedConflictsChange(event.target.checked)} />
      <span>{t('content.install_compat_override')}</span>
    </label>}
  </section>;
}
