import { AlertTriangle, CheckCircle2, ChevronDown, HelpCircle } from 'lucide-react';
import { useT } from '../../lib/i18n';
import type {
  CandidateMetadataWarning,
  PreInstallFinding,
  PreInstallMod,
} from '../../lib/installCompatibilityContract';
import {
  groupModNames,
  groupPreInstallFindings,
  type PresentedCompatibilityFinding,
  usefulUnknownFindings,
} from '../../lib/installCompatibilityPresentation';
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

function uniqueMods(mods: readonly PreInstallMod[]): PreInstallMod[] {
  const unique = new Map<string, PreInstallMod>();
  for (const mod of mods) {
    const key = JSON.stringify([mod.role, mod.name]);
    const current = unique.get(key);
    if (current) {
      const versions = [...new Set([...current.versions, ...mod.versions])];
      unique.set(key, { ...current, versions });
    } else {
      unique.set(key, { ...mod, versions: [...mod.versions] });
    }
  }
  return [...unique.values()];
}

function modLabel(mod: PreInstallMod, t: ReturnType<typeof useT>): string {
  const name = mod.name.trim() || t('content.install_compat_unknown_mod');
  const versions = [...new Set(mod.versions.filter(Boolean))];
  const version = versions.length ? ` (${versions.join(', ')})` : '';
  const role = t(`content.install_compat_role_${mod.role}` as MessageKey);
  return `${name}${version} — ${role}`;
}

function compactNames(names: readonly string[], limit = 3): string {
  if (names.length <= limit) return names.join(' · ');
  return `${names.slice(0, limit).join(' · ')} +${names.length - limit}`;
}

function ParticipantList({ mods }: { mods: readonly PreInstallMod[] }) {
  const t = useT();
  return <ul className="content-compatibility-review__participants" role="list">
    {uniqueMods(mods).map((mod) => <li key={JSON.stringify([mod.role, mod.name, [...mod.versions].sort()])}>
      <span className="content-compatibility-review__list-marker" aria-hidden="true">•</span>
      <span className="content-compatibility-review__participant-label">{modLabel(mod, t)}</span>
    </li>)}
  </ul>;
}

function unknownReasonKey(reason: string): MessageKey {
  if (reason.startsWith('dependency_')) return 'content.install_compat_unknown_reason_dependency';
  if (reason === 'environment_version_unknown') return 'content.install_compat_unknown_reason_environment';
  if (reason.startsWith('loader_')) return 'content.install_compat_unknown_reason_loader';
  if (reason.startsWith('metadata_') || reason === 'mod_identity_unknown') {
    return 'content.install_compat_unknown_reason_metadata';
  }
  if (reason.startsWith('incompatibility_') || reason === 'declared_incompatibility') {
    return 'content.install_compat_unknown_reason_incompatibility';
  }
  return 'content.install_compat_unknown_reason_default';
}

function issueTitle(group: PresentedCompatibilityFinding, t: ReturnType<typeof useT>): string {
  const target = group.related[0];
  switch (group.kind) {
    case 'duplicate':
      return t('content.install_compat_title_duplicate');
    case 'missingDependency':
      return t('content.install_compat_title_missing_unknown');
    case 'incompatibility': {
      const multiple = group.related.length > 1;
      if (group.presentationStatus === 'potential') {
        return multiple
          ? t('content.install_compat_title_incompatibility_potential_multiple')
          : target
            ? t('content.install_compat_title_incompatibility_potential_target', { target: target.name })
            : t('content.install_compat_title_potential');
      }
      return multiple
        ? t('content.install_compat_title_incompatibility_multiple')
        : target
          ? t('content.install_compat_title_incompatibility_target', { target: target.name })
          : t('content.install_compat_title_incompatibility');
    }
    case 'loader':
      return t(group.presentationStatus === 'potential'
        ? 'content.install_compat_title_loader_potential'
        : 'content.install_compat_title_loader');
    case 'dependency':
      if (group.presentationStatus === 'confirmed' && target?.role === 'installed') {
        return t('content.install_compat_title_update', { name: target.name });
      }
      if (group.presentationStatus === 'potential' && target) {
        return t('content.install_compat_title_dependency_potential_target', { target: target.name });
      }
      return t(group.presentationStatus === 'potential'
        ? 'content.install_compat_title_dependency_potential'
        : 'content.install_compat_title_dependency');
    default:
      return t(`content.install_compat_kind_${group.kind}`);
  }
}

function issueShort(group: PresentedCompatibilityFinding, t: ReturnType<typeof useT>): string | null {
  const target = group.related[0];
  const installed = target
    ? target.versions.filter(Boolean).join(', ') || t('content.install_compat_unknown_version')
    : t('content.install_compat_unknown_version');
  const required = group.requirements[0] || t('content.install_compat_unknown_version');
  switch (group.kind) {
    case 'duplicate': {
      const count = new Set(group.participants.map((mod) => mod.name.trim()).filter(Boolean)).size;
      return t('content.install_compat_duplicate_short', { count: String(count) });
    }
    case 'missingDependency':
      return t(group.presentationStatus === 'potential'
        ? 'content.install_compat_missing_dependency_potential_short'
        : 'content.install_compat_missing_dependency_short', { source: group.source?.name ?? '' });
    case 'incompatibility':
      if (!group.source || group.related.length === 0) return null;
      if (group.presentationStatus === 'potential') {
        return t('content.install_compat_incompatibility_potential_short');
      }
      return t('content.install_compat_incompatibility_short_targets', {
        source: group.source.name,
        targets: group.related.map((mod) => mod.name).join(', '),
      });
    case 'loader':
      return t(group.presentationStatus === 'potential'
        ? 'content.install_compat_loader_potential_short'
        : 'content.install_compat_loader_short');
    case 'dependency':
      if (!group.source || !target) return null;
      return group.presentationStatus === 'potential'
        ? t('content.install_compat_dependency_potential_short', {
          target: target.name,
          installed,
        })
        : t(target.role === 'installed'
          ? 'content.install_compat_dependency_short'
          : 'content.install_compat_dependency_selected_short', {
          target: target.name,
          required,
          installed,
        });
    default:
      return null;
  }
}

function IssueDetails({ group }: { group: PresentedCompatibilityFinding }) {
  const t = useT();
  const target = group.related[0];
  const source = group.source;

  if (group.kind === 'duplicate') {
    return <ParticipantList mods={group.participants} />;
  }

  if (group.kind === 'missingDependency') {
    return <>
      <p>{t(group.presentationStatus === 'potential'
        ? 'content.install_compat_missing_dependency_unknown_potential'
        : 'content.install_compat_missing_dependency_unknown', {
        source: source?.name ?? t('content.install_compat_unknown_mod'),
      })}</p>
      {source && <ParticipantList mods={[source]} />}
    </>;
  }

  if (group.kind === 'dependency' && target) {
    if (group.presentationStatus === 'potential') {
      // Several installed mods may depend on the same target. Keep one compact
      // row and list the affected sources here, once each.
      const relations = new Map<string, { source: PreInstallMod; requirement: string | null }>();
      for (const finding of group.findings) {
        if (!finding.source) continue;
        const key = JSON.stringify([finding.source.name, finding.source.role, finding.requirement ?? '']);
        if (!relations.has(key)) {
          relations.set(key, { source: finding.source, requirement: finding.requirement });
        }
      }
      const rows = relations.size > 0
        ? [...relations.values()]
        : source ? [{ source, requirement: group.requirements[0] ?? null }] : [];
      return <>
        {rows.map(({ source: rowSource, requirement }) => <p key={JSON.stringify([rowSource.name, rowSource.role, requirement ?? ''])}>
          {t(target.role === 'installed'
            ? 'content.install_compat_dependency_potential_installed'
            : 'content.install_compat_dependency_potential_selected', {
            source: rowSource.name,
            target: target.name,
            required: requirement || t('content.install_compat_unknown_version'),
            installed: target.versions.filter(Boolean).join(', ') || t('content.install_compat_unknown_version'),
          })}
        </p>)}
        <ParticipantList mods={[...group.sources, target]} />
      </>;
    }
    if (!source) return null;
    return <>
      <p>{t(target.role === 'installed'
        ? 'content.install_compat_dependency_mismatch'
        : 'content.install_compat_dependency_selected', {
        source: source.name,
        target: target.name,
        required: group.requirements[0] || t('content.install_compat_unknown_version'),
        installed: target.versions.filter(Boolean).join(', ') || t('content.install_compat_unknown_version'),
      })}</p>
      <p>{t(target.role === 'installed'
        ? 'content.install_compat_action_update'
        : 'content.install_compat_action_selected', { target: target.name, source: source.name })}</p>
      <ParticipantList mods={[source, target]} />
    </>;
  }

  if (group.kind === 'incompatibility' && source) {
    const allRelatedCandidates = group.related.every((mod) => mod.role === 'candidate');
    const allRelatedInstalled = group.related.every((mod) => mod.role === 'installed');
    const message: MessageKey = group.presentationStatus === 'potential'
      ? 'content.install_compat_incompatibility_potential'
      : source.role === 'candidate' && allRelatedCandidates
        ? 'content.install_compat_incompatibility_selected'
        : source.role === 'candidate' && allRelatedInstalled
          ? 'content.install_compat_incompatibility_installed'
          : source.role === 'installed' && allRelatedCandidates
            ? 'content.install_compat_incompatibility_installed_source'
            : 'content.install_compat_incompatibility_mixed';
    return <>
      <p>{t(message, {
        source: source.name,
        target: group.related.map((mod) => mod.name).join(', '),
      })}</p>
      <ParticipantList mods={[source, ...group.related]} />
    </>;
  }

  if (group.kind === 'loader' && source) {
    return <>
      <p>{t('content.install_compat_kind_loader')}</p>
      <ParticipantList mods={[source, ...group.related]} />
    </>;
  }

  return <>
    <p>{t(`content.install_compat_kind_${group.kind}`)}</p>
    {source && <ParticipantList mods={[source, ...group.related]} />}
    {group.requirements.length > 0 && <p className="content-compatibility-review__related-mods">
      {t('content.install_compat_requirement')} {group.requirements.join(', ')}
    </p>}
  </>;
}

function IssueGroup({ group }: { group: PresentedCompatibilityFinding }) {
  const t = useT();
  const names = groupModNames(group);
  const short = issueShort(group, t);
  return <details
    className={`content-compatibility-review__issue content-compatibility-review__issue--${group.presentationStatus}`}
    data-kind={group.kind}
    data-testid="compat-issue"
  >
    <summary className="content-compatibility-review__issue-summary">
      <span className="content-compatibility-review__issue-marker" aria-hidden="true" />
      <span className="content-compatibility-review__issue-text">
        <strong>{issueTitle(group, t)}</strong>
        {names.length > 0 && <span className="content-compatibility-review__issue-mods">{compactNames(names)}</span>}
        {short && <span className="content-compatibility-review__issue-short">{short}</span>}
      </span>
      <ChevronDown className="content-compatibility-review__issue-chevron" size={14} aria-hidden="true" />
    </summary>
    <div className="content-compatibility-review__issue-details">
      <IssueDetails group={group} />
    </div>
  </details>;
}

function UnknownSummary({ groups }: { groups: PresentedCompatibilityFinding[] }) {
  const t = useT();
  const names = [...new Set(groups.flatMap((group) => {
    const mods = [...group.sources, ...group.related];
    return mods.map((mod) => mod.name.trim()).filter(Boolean);
  }))];
  const reasons = [...new Set(groups.map((group) => unknownReasonKey(group.reason)))];

  return <details className="content-compatibility-review__unknown">
    <summary className="content-compatibility-review__unknown-summary">
      <HelpCircle size={14} aria-hidden="true" />
      <span className="content-compatibility-review__unknown-title">
        {t('content.install_compat_unknown_heading')}
      </span>
      {names.length > 0 && <span className="content-compatibility-review__unknown-mods">{compactNames(names)}</span>}
      <ChevronDown className="content-compatibility-review__issue-chevron" size={14} aria-hidden="true" />
    </summary>
    <div className="content-compatibility-review__unknown-details">
      <p>{t('content.install_compat_unknown_short_reason')}</p>
      <ul className="content-compatibility-review__unknown-reasons" role="list">
        {reasons.map((reason) => <li key={reason}>
          <span className="content-compatibility-review__list-marker" aria-hidden="true">•</span>
          <span>{t(reason)}</span>
        </li>)}
      </ul>
    </div>
  </details>;
}

function DuplicateAggregate({ groups }: { groups: PresentedCompatibilityFinding[] }) {
  const t = useT();
  const uniqueMods = new Map<string, { name: string; roles: Set<PreInstallMod['role']>; versions: Set<string> }>();
  for (const group of groups) {
    for (const mod of group.participants) {
      const name = mod.name.trim();
      const key = name ? name.toLocaleLowerCase() : `unknown:${mod.role}:${[...mod.versions].sort().join(',')}`;
      const current = uniqueMods.get(key) ?? { name, roles: new Set(), versions: new Set() };
      current.roles.add(mod.role);
      for (const version of mod.versions) {
        if (version.trim()) current.versions.add(version);
      }
      uniqueMods.set(key, current);
    }
  }
  const mods = [...uniqueMods.values()];
  const summaryNames = [...new Set(mods.map((mod) => mod.name || t('content.install_compat_unknown_mod')))];
  const roleOrder: PreInstallMod['role'][] = ['candidate', 'dependency', 'installed'];
  const modLabel = (mod: (typeof mods)[number]): string => {
    const name = mod.name || t('content.install_compat_unknown_mod');
    const versions = [...mod.versions];
    const version = versions.length ? ` (${versions.join(', ')})` : '';
    const roles = [...mod.roles]
      .sort((a, b) => roleOrder.indexOf(a) - roleOrder.indexOf(b))
      .map((role) => t(`content.install_compat_role_${role}` as MessageKey))
      .join(', ');
    return `${name}${version} — ${roles}`;
  };

  return <details className="content-compatibility-review__duplicates" data-kind="duplicate-aggregate" data-testid="duplicates">
    <summary data-testid="duplicates-summary" className="content-compatibility-review__issue-summary content-compatibility-review__duplicates-summary">
      <span className="content-compatibility-review__issue-marker" aria-hidden="true" />
      <span className="content-compatibility-review__issue-text">
        <strong>{t('content.install_compat_duplicate_aggregate_title', { count: String(groups.length) })}</strong>
        {summaryNames.length > 0 && <span className="content-compatibility-review__issue-mods">
          {compactNames(summaryNames)}
        </span>}
      </span>
      <ChevronDown className="content-compatibility-review__issue-chevron" size={14} aria-hidden="true" />
    </summary>
    <div className="content-compatibility-review__duplicates-details">
      <p>{t('content.install_compat_duplicate_aggregate_short')}</p>
      <div className="content-compatibility-review__duplicates-mods" data-testid="duplicates-mods">
        <h5>{t('content.install_compat_duplicate_affected_mods', { count: String(mods.length) })}</h5>
        <ul className="content-compatibility-review__duplicates-mods-list" role="list">
          {mods.map((mod) => <li key={mod.name.toLocaleLowerCase() || modLabel(mod)}>
            <span className="content-compatibility-review__list-marker" aria-hidden="true">•</span>
            <span className="content-compatibility-review__participant-label">{modLabel(mod)}</span>
          </li>)}
        </ul>
      </div>
      <details className="content-compatibility-review__duplicates-technical" data-testid="duplicates-technical">
        <summary>
          <span>{t('content.install_compat_duplicate_technical_details', { count: String(groups.length) })}</span>
          <ChevronDown className="content-compatibility-review__issue-chevron" size={13} aria-hidden="true" />
        </summary>
        <div className="content-compatibility-review__duplicates-groups">
          {groups.map((group, index) => {
            const count = new Set(group.participants.map((participant) => participant.name.trim()).filter(Boolean)).size;
            return <section key={group.id} className="content-compatibility-review__duplicate-group" data-testid="duplicate-group">
              <h5>{t('content.install_compat_duplicate_group_title', {
                index: String(index + 1),
                count: String(count),
              })}</h5>
              <ParticipantList mods={group.participants} />
            </section>;
          })}
        </div>
      </details>
    </div>
  </details>;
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
  const confirmedConflicts = visibleFindings.filter((finding) =>
    finding.presentationStatus === 'confirmed' && finding.kind !== 'missingDependency');
  const dependencyInfo = visibleFindings.filter((finding) =>
    finding.presentationStatus === 'confirmed' && finding.kind === 'missingDependency');
  const potentialProblems = visibleFindings.filter((finding) => finding.presentationStatus === 'potential');
  const duplicateProblems = potentialProblems.filter((finding) => finding.kind === 'duplicate');
  const otherPotentialProblems = potentialProblems.filter((finding) => finding.kind !== 'duplicate');
  const unknownProblems = usefulUnknownFindings(visibleFindings);

  return <section className="content-compatibility-review" data-status={status} data-testid="compatibility-review" aria-label={statusText}>
    <div className="content-compatibility-review__status" role="status">
      <StatusIcon className="content-compatibility-review__status-icon" size={17} aria-hidden="true" />
      <div>
        <strong className="content-compatibility-review__status-title">{statusText}</strong>
        <p className="content-compatibility-review__status-description">{statusDescription}</p>
      </div>
    </div>

    {confirmedConflicts.length > 0 && <section className="content-compatibility-review__group" aria-label={t('content.install_compat_group_confirmed')}>
      <h4>{t('content.install_compat_group_confirmed')}</h4>
      {confirmedConflicts.map((group) => <IssueGroup key={group.id} group={group} />)}
    </section>}

    {dependencyInfo.length > 0 && <section className="content-compatibility-review__group" aria-label={t('content.install_compat_group_dependency_info')}>
      <h4>{t('content.install_compat_group_dependency_info')}</h4>
      {dependencyInfo.map((group) => <IssueGroup key={group.id} group={group} />)}
    </section>}

    {potentialProblems.length > 0 && <section className="content-compatibility-review__group" aria-label={t('content.install_compat_group_potential')}>
      <h4>{t('content.install_compat_group_potential')}</h4>
      {duplicateProblems.length > 0 && <DuplicateAggregate groups={duplicateProblems} />}
      {otherPotentialProblems.map((group) => <IssueGroup key={group.id} group={group} />)}
    </section>}

    {unknownProblems.length > 0 && <UnknownSummary groups={unknownProblems} />}

    {candidateMetadataWarnings.length > 0 && <details className="content-compatibility-review__details">
      <summary>{t('content.install_compat_unverified_candidates')} ({candidateMetadataWarnings.length})</summary>
      <ul className="content-compatibility-review__metadata-warnings" role="list">
        {candidateMetadataWarnings.map((warning, index) => <li key={`${warning.candidateName}-${index}`}>
          <span className="content-compatibility-review__list-marker" aria-hidden="true">•</span>
          <span className="content-compatibility-review__participant-label">
            <strong>{warning.candidateName}{warning.candidateVersion ? ` (${warning.candidateVersion})` : ''}:</strong>{' '}
            {t(`content.install_compat_metadata_${warning.issue}`)}
          </span>
        </li>)}
      </ul>
    </details>}

    {decision.requiresOverride && <div>
      <label className="content-compatibility-review__override">
        <input data-testid="compat-override" type="checkbox" checked={allowConfirmedConflicts} onChange={(event) => onAllowConfirmedConflictsChange(event.target.checked)} />
        <span>{t('content.install_compat_override')}</span>
      </label>
      <p className="content-compatibility-review__override-warning">{t('content.install_compat_override_warning')}</p>
    </div>}
  </section>;
}
