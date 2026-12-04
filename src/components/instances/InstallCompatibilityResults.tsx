import { AlertTriangle, CheckCircle2, HelpCircle } from 'lucide-react';
import { useT } from '../../lib/i18n';
import type {
  CandidateMetadataWarning,
  PreInstallFinding,
  PreInstallMod,
} from '../../lib/installCompatibilityContract';
import { groupPreInstallFindings, type PresentedCompatibilityFinding } from '../../lib/installCompatibilityPresentation';
import { getInstallReviewDecision } from '../../lib/installCompatibilityPolicy';
import type { MessageKey } from '../../lib/i18n/en';

interface Props {
  preInstallComplete: boolean;
  preInstallFindings: PreInstallFinding[];
  candidateMetadataWarnings: CandidateMetadataWarning[];
  allowConfirmedConflicts: boolean;
  onAllowConfirmedConflictsChange: (allow: boolean) => void;
}

type ReviewStatus = 'confirmed' | 'potential' | 'incomplete' | 'clear';

function modLabel(mod: PreInstallMod, t: ReturnType<typeof useT>, withVersion = true): string {
  const name = mod.name.trim() || t('content.install_compat_unknown_mod');
  const versions = withVersion ? [...new Set(mod.versions.filter(Boolean))] : [];
  const version = versions.length ? ` (${versions.join(', ')})` : '';
  const role = t(`content.install_compat_role_${mod.role}` as MessageKey);
  return `${name}${version} — ${role}`;
}

/**
 * Unknown findings all share one user-facing meaning: the launcher could not
 * obtain enough information. Technical causes stay out of the card, and every
 * candidate is listed once with its role instead of repeating the same
 * explanation per finding.
 */
function uniqueUnknownCandidates(findings: readonly PresentedCompatibilityFinding[]): PreInstallMod[] {
  const unique = new Map<string, PreInstallMod>();
  const add = (mod: PreInstallMod) => {
    if (mod.role === 'installed') return;
    const name = mod.name.trim();
    // Named candidates merge their versions; unnamed ones stay distinct by
    // version so two unrelated unknown files do not collapse into one row.
    const key = name
      ? JSON.stringify([mod.role, name])
      : JSON.stringify([mod.role, '', [...mod.versions].sort()]);
    const existing = unique.get(key);
    if (existing) {
      for (const version of mod.versions) {
        if (!existing.versions.includes(version)) existing.versions.push(version);
      }
    } else {
      unique.set(key, { ...mod, versions: [...mod.versions] });
    }
  };
  for (const finding of findings) {
    if (finding.source) add(finding.source);
    // An unverified incompatibility may attribute the installed counterpart as
    // the source; its candidate side still belongs in the list.
    for (const related of finding.related) add(related);
  }
  return [...unique.values()];
}

function UnknownCandidateList({ findings }: { findings: readonly PresentedCompatibilityFinding[] }) {
  const t = useT();
  return <ul className="content-compatibility-review__unknown-candidates" role="list">
    {uniqueUnknownCandidates(findings).map((mod) => <li key={JSON.stringify([mod.role, mod.name, [...mod.versions].sort()])}>
      <span className="content-compatibility-review__list-marker" aria-hidden="true">•</span>
      <span className="content-compatibility-review__participant-label">{modLabel(mod, t, false)}</span>
    </li>)}
  </ul>;
}

export function InstallCompatibilityResults({
  preInstallComplete,
  preInstallFindings,
  candidateMetadataWarnings,
  allowConfirmedConflicts,
  onAllowConfirmedConflictsChange,
}: Props) {
  const t = useT();
  const analysisIncomplete = !preInstallComplete || candidateMetadataWarnings.length > 0;
  const decision = getInstallReviewDecision(preInstallFindings, analysisIncomplete);
  const status: ReviewStatus = decision.status;
  const statusText = t(`content.install_compat_status_${status}`);
  const hasUnknown = decision.hasUnknown || analysisIncomplete;
  const descriptionKey = status === 'potential' && hasUnknown
    ? 'content.install_compat_description_potential_unknown'
    : `content.install_compat_description_${status}`;
  const statusDescription = t(descriptionKey as MessageKey);
  const StatusIcon = status === 'confirmed' ? AlertTriangle : status === 'clear' ? CheckCircle2 : HelpCircle;
  const visibleFindings = groupPreInstallFindings(preInstallFindings);
  // Every finding that can block the install must be visible without opening
  // "More details"; secondary kinds only stay collapsed while harmless.
  const primaryFindings = visibleFindings.filter((finding) =>
    finding.kind === 'duplicate' || finding.kind === 'dependency' || finding.kind === 'missingDependency'
      || finding.kind === 'incompatibility' || finding.presentationStatus !== 'potential'
  );
  const secondaryFindings = visibleFindings.filter((finding) => !primaryFindings.includes(finding));
  const statusGroups: PreInstallFinding['status'][] = ['confirmed', 'potential', 'unknown'];
  const primaryGroups = statusGroups.flatMap((findingStatus) => {
    const matches = primaryFindings.filter((finding) => finding.presentationStatus === findingStatus);
    return matches.length ? [{ status: findingStatus, findings: matches }] : [];
  });
  const groups = statusGroups.flatMap((findingStatus) => {
    const matches = secondaryFindings.filter((finding) => finding.presentationStatus === findingStatus);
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

    {primaryGroups.map((group) => {
      // An unknown-only review already has the same wording in its status
      // headline; a second group heading would repeat it. Mixed reviews keep
      // the heading so the two groups stay visually separate.
      const showGroupHeading = group.status !== 'unknown' || primaryGroups.length > 1;
      return <section key={`primary-${group.status}`} className="content-compatibility-review__group content-compatibility-review__primary-group" aria-label={t(`content.install_compat_group_${group.status}`)}>
      {showGroupHeading && <h4>{t(`content.install_compat_group_${group.status}`)}</h4>}
      {group.status === 'unknown'
        ? <UnknownCandidateList findings={group.findings} />
        : <div className="content-compatibility-review__detail-list">
        {group.findings.map((finding, index) => {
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
                <ul className="content-compatibility-review__participants" role="list">{finding.participants.map((mod) => <li key={`${mod.role}-${mod.name}-${mod.versions.join(',')}`}>
                  <span className="content-compatibility-review__list-marker" aria-hidden="true">•</span>
                  <span className="content-compatibility-review__participant-label">{modLabel(mod, t)}</span>
                </li>)}</ul>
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
        </div>}
    </section>;
    })}

    {hasDetails && <details className="content-compatibility-review__details">
      <summary>{t('content.install_compat_details')}</summary>
      <div className="content-compatibility-review__detail-list">
        {groups.map((group) => <section key={group.status} className="content-compatibility-review__group">
          <h4>{t(`content.install_compat_group_${group.status}`)}</h4>
          {group.status === 'unknown'
            ? <UnknownCandidateList findings={group.findings} />
            : group.findings.map((finding, index) => <article key={`${group.status}-${index}`} className="content-compatibility-review__finding">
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
          <ul className="content-compatibility-review__metadata-warnings" role="list">
            {candidateMetadataWarnings.map((warning, index) => <li key={`${warning.candidateName}-${index}`}>
              <span className="content-compatibility-review__list-marker" aria-hidden="true">•</span>
              <span className="content-compatibility-review__participant-label">
                <strong>{warning.candidateName}{warning.candidateVersion ? ` (${warning.candidateVersion})` : ''}:</strong>{' '}
                {t(`content.install_compat_metadata_${warning.issue}`)}
              </span>
            </li>)}
          </ul>
        </section>}
      </div>
    </details>}

    {decision.requiresOverride && <div>
      <label className="content-compatibility-review__override">
        <input type="checkbox" checked={allowConfirmedConflicts} onChange={(event) => onAllowConfirmedConflictsChange(event.target.checked)} />
        <span>{t('content.install_compat_override')}</span>
      </label>
      <p className="content-compatibility-review__override-warning">{t('content.install_compat_override_warning')}</p>
    </div>}
  </section>;
}
