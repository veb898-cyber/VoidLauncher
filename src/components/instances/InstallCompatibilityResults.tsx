import { AlertTriangle, CheckCircle2, HelpCircle } from 'lucide-react';
import { useT } from '../../lib/i18n';
import type {
  CandidateMetadataWarning,
  InstallCompatibility,
  InstallCompatibilityFinding,
  PreInstallFinding,
  PreInstallMod,
} from '../../lib/installCompatibilityContract';
import { groupPreInstallFindings } from '../../lib/installCompatibilityPresentation';
import type { MessageKey } from '../../lib/i18n/en';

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

function modLabel(mod: PreInstallMod, t: ReturnType<typeof useT>): string {
  const name = mod.name || t('content.install_compat_unknown_mod');
  const versions = [...new Set(mod.versions.filter(Boolean))];
  const version = versions.length ? ` (${versions.join(', ')})` : '';
  const role = t(`content.install_compat_role_${mod.role}` as MessageKey);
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
  const hasPotential = preInstallFindings.some((finding) => finding.status === 'potential');
  const hasUnknown = preInstallFindings.some((finding) => finding.status === 'unknown');
  const descriptionKey = status === 'potential' && hasPotential && hasUnknown
    ? 'content.install_compat_description_potential_unknown'
    : `content.install_compat_description_${status}`;
  const statusDescription = t(descriptionKey as MessageKey);
  const StatusIcon = status === 'confirmed' ? AlertTriangle : status === 'clear' ? CheckCircle2 : HelpCircle;
  const visibleFindings = groupPreInstallFindings(preInstallFindings);
  const primaryFindings = visibleFindings.filter((finding) =>
          finding.kind === 'duplicate' || finding.kind === 'dependency' || finding.kind === 'missingDependency' || finding.kind === 'incompatibility' || finding.status === 'unknown'
  );
  const secondaryFindings = visibleFindings.filter((finding) => !primaryFindings.includes(finding));
  const statusGroups: InstallCompatibilityFinding['status'][] = ['confirmed', 'potential', 'unknown'];
  const groups = statusGroups.flatMap((findingStatus) => {
    const matches = secondaryFindings.filter((finding) => finding.status === findingStatus);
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

    {primaryFindings.length > 0 && <section className="content-compatibility-review__detail-list" aria-label={t('content.install_compat_primary_issues')}>
      {primaryFindings.map((finding, index) => {
        const source = finding.source;
        const target = finding.related[0];
        const allRelatedCandidates = finding.related.every((mod) => mod.role === 'candidate');
        const allRelatedInstalled = finding.related.every((mod) => mod.role === 'installed');
        const incompatibilityMessage = finding.status === 'potential'
          ? 'content.install_compat_incompatibility_potential'
          : source?.role === 'candidate' && allRelatedCandidates
            ? 'content.install_compat_incompatibility_selected'
            : source?.role === 'candidate' && allRelatedInstalled
              ? 'content.install_compat_incompatibility_installed'
              : source?.role === 'installed' && allRelatedCandidates
                ? 'content.install_compat_incompatibility_installed_source'
                : 'content.install_compat_incompatibility_mixed';
        const heading = finding.kind === 'duplicate'
          ? t('content.install_compat_title_duplicate')
          : finding.status === 'unknown'
          ? `${t('content.install_compat_title_unknown', { name: source?.name ?? t('content.install_compat_unknown_mod') })}${source ? ` — ${t(`content.install_compat_role_${source.role}` as MessageKey)}` : ''}`
          : finding.kind === 'missingDependency'
            ? t(finding.status === 'confirmed' ? 'content.install_compat_title_missing' : 'content.install_compat_title_potential')
          : finding.kind === 'incompatibility'
            ? t(finding.status === 'potential' ? 'content.install_compat_title_potential' : 'content.install_compat_title_incompatibility')
          : finding.kind === 'dependency' && finding.status === 'confirmed' && target?.role === 'installed'
              ? t('content.install_compat_title_update', { name: target.name })
              : finding.kind === 'dependency'
                ? t(finding.status === 'potential' ? 'content.install_compat_title_potential' : 'content.install_compat_title_pair')
                : t(`content.install_compat_kind_${finding.kind}`);
        return <article key={`${finding.kind}-${index}`} className="content-compatibility-review__finding">
          <strong>{heading}</strong>
          {finding.kind === 'duplicate'
            ? <>
              <p>{t('content.install_compat_duplicate_explanation')}</p>
              <ul>{finding.participants.map((mod) => <li key={`${mod.role}-${mod.name}-${mod.versions.join(',')}`}>{modLabel(mod, t)}</li>)}</ul>
            </>
            : finding.status === 'unknown' && source
              ? <>
                <p>{t('content.install_compat_unknown_general')}</p>
                {finding.unknownCauses.map((cause, causeIndex) => {
                  const supportedReasons = new Set([
                    'metadata_unavailable', 'metadata_incomplete', 'mod_identity_unknown',
                    'loader_compatibility_unknown', 'dependency_side_unknown', 'dependency_kind_unknown',
                    'environment_version_unknown', 'incompatibility_unverified',
                    'dependency_version_unknown', 'dependency_version_unverified',
                  ]);
                  const reasonKey = supportedReasons.has(cause.reason)
                    ? `content.install_compat_unknown_reason_${cause.reason}`
                    : 'content.install_compat_unknown_reason_default';
                  return <div key={`${cause.reason}-${causeIndex}`}>
                    <p>{t(reasonKey as MessageKey)}</p>
                    {cause.related.length > 0 && <p className="content-compatibility-review__related-mods">{cause.related.map((mod) => modLabel(mod, t)).join(' · ')}</p>}
                    {cause.requirement && <p className="content-compatibility-review__related-mods">{t('content.install_compat_requirement')} {cause.requirement}</p>}
                  </div>;
                })}
              </>
          : finding.kind === 'dependency' && source && target && finding.status === 'confirmed'
            ? <>
              <p>{t(target.role === 'installed' ? 'content.install_compat_dependency_mismatch' : 'content.install_compat_dependency_selected', {
                source: source.name,
                target: target.name,
                required: finding.requirement || t('content.install_compat_unknown_version'),
                installed: target.versions.join(', ') || t('content.install_compat_unknown_version'),
              })}</p>
              <p>{t(target.role === 'installed' ? 'content.install_compat_action_update' : 'content.install_compat_action_selected', { target: target.name, source: source.name })}</p>
            </>
            : finding.kind === 'dependency' && source && target && finding.status === 'potential'
              ? <p>{t(target.role === 'installed' ? 'content.install_compat_dependency_potential_installed' : 'content.install_compat_dependency_potential_selected', {
                source: source.name,
                target: target.name,
                required: finding.requirement || t('content.install_compat_unknown_version'),
                installed: target.versions.join(', ') || t('content.install_compat_unknown_version'),
              })}</p>
            : finding.kind === 'incompatibility' && source && target && finding.status !== 'unknown'
              ? <p>{t(incompatibilityMessage, {
                source: source.name,
                target: finding.related.map((mod) => mod.name).join(', '),
              })}</p>
            : finding.kind === 'missingDependency' && source && finding.status === 'confirmed'
              ? <p>{t('content.install_compat_missing_dependency', { source: source.name })}</p>
            : finding.kind === 'missingDependency' && source && finding.status === 'potential'
              ? <p>{t('content.install_compat_missing_dependency_potential', { source: source.name })}</p>
              : <p>{t(finding.status === 'unknown' ? 'content.install_compat_unknown_message' : 'content.install_compat_potential_message', { name: source?.name ?? t('content.install_compat_unknown_mod') })}</p>}
        </article>;
      })}
    </section>}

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

    {status === 'confirmed' && <div>
      <label className="content-compatibility-review__override">
        <input type="checkbox" checked={allowConfirmedConflicts} onChange={(event) => onAllowConfirmedConflictsChange(event.target.checked)} />
        <span>{t('content.install_compat_override')}</span>
      </label>
      <p className="content-compatibility-review__override-warning">{t('content.install_compat_override_warning')}</p>
    </div>}
  </section>;
}
