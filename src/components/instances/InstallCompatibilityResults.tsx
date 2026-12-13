import { useEffect, useState, type ReactNode } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  CircleAlert,
  Copy,
  FileWarning,
  HelpCircle,
  Layers,
  Package,
  PackageX,
} from 'lucide-react';
import { useT } from '../../lib/i18n';
import type {
  CandidateMetadataWarning,
  PreInstallFinding,
} from '../../lib/installCompatibilityContract';
import {
  groupModNames,
  groupPreInstallFindings,
  type PresentedCompatibilityFinding,
  usefulUnknownFindings,
} from '../../lib/installCompatibilityPresentation';
import { getInstallReviewDecision } from '../../lib/installCompatibilityPolicy';
import {
  compatibilityFindingShort,
  compatibilityFindingTitle,
  duplicateAggregateShort,
  duplicateAggregateTitle,
  metadataWarningShort,
  metadataWarningTitle,
  type CompatibilityExplanationTarget,
  type CompatibilityReviewContext,
  type CompatibilityReviewUpdate,
} from '../../lib/installCompatibilityExplanation';
import type { MessageKey } from '../../lib/i18n/en';
import { CompatibilityFindingModal } from './CompatibilityFindingModal';

interface Props {
  preInstallComplete: boolean;
  preInstallFindings: PreInstallFinding[];
  candidateMetadataWarnings: CandidateMetadataWarning[];
  allowConfirmedConflicts: boolean;
  onAllowConfirmedConflictsChange: (allow: boolean) => void;
  /** Explicit scenario, so update reviews never use install-only wording. */
  context?: CompatibilityReviewContext['mode'];
  updates?: readonly CompatibilityReviewUpdate[];
}

type ReviewStatus = 'confirmed' | 'potential' | 'incomplete' | 'clear';

type TargetRef =
  | { type: 'finding'; id: string }
  | { type: 'duplicates' }
  | { type: 'metadata'; key: string };

function compactNames(names: readonly string[], limit = 3): string {
  if (names.length <= limit) return names.join(' · ');
  return `${names.slice(0, limit).join(' · ')} +${names.length - limit}`;
}

function metadataKey(warning: CandidateMetadataWarning): string {
  return JSON.stringify([
    warning.candidateName,
    warning.candidateVersion ?? '',
    warning.issue,
  ]);
}

function findingIcon(group: PresentedCompatibilityFinding): ReactNode {
  if (group.kind === 'duplicate') return <Copy size={14} aria-hidden="true" />;
  if (group.kind === 'missingDependency') return <PackageX size={14} aria-hidden="true" />;
  if (group.kind === 'dependency') return <Package size={14} aria-hidden="true" />;
  if (group.kind === 'loader') return <Layers size={14} aria-hidden="true" />;
  if (group.presentationStatus === 'unknown' || group.kind === 'metadata') {
    return <HelpCircle size={14} aria-hidden="true" />;
  }
  if (group.presentationStatus === 'confirmed') return <AlertTriangle size={14} aria-hidden="true" />;
  return <CircleAlert size={14} aria-hidden="true" />;
}

interface FindingRowProps {
  title: string;
  names: readonly string[];
  short: string | null;
  status: 'confirmed' | 'potential' | 'unknown' | 'metadata';
  kind: string;
  icon: ReactNode;
  onOpen: () => void;
  testId?: string;
}

function FindingRow({
  title,
  names,
  short,
  status,
  kind,
  icon,
  onOpen,
  testId = 'compat-issue',
}: FindingRowProps) {
  const t = useT();
  return <div
    className={`content-compatibility-review__row content-compatibility-review__row--${status}`}
    data-status={status}
    data-kind={kind}
    data-testid={testId}
  >
    <span className="content-compatibility-review__row-icon">{icon}</span>
    <span className="content-compatibility-review__row-text">
      <strong>{title}</strong>
      {names.length > 0 && <span className="content-compatibility-review__row-mods">{compactNames(names)}</span>}
      {short && <span className="content-compatibility-review__row-short">{short}</span>}
    </span>
    <button
      type="button"
      className="content-compatibility-review__help"
      aria-label={t('content.install_compat_explain_issue', { title })}
      data-testid="compat-details-open"
      onClick={onOpen}
    >
      <HelpCircle size={15} aria-hidden="true" />
    </button>
  </div>;
}

export function InstallCompatibilityResults({
  preInstallComplete,
  preInstallFindings,
  candidateMetadataWarnings,
  allowConfirmedConflicts,
  onAllowConfirmedConflictsChange,
  context = 'install',
  updates = [],
}: Props) {
  const t = useT();
  const reviewContext: CompatibilityReviewContext = { mode: context, updates };
  const [openTarget, setOpenTarget] = useState<TargetRef | null>(null);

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

  const resolvedTarget: CompatibilityExplanationTarget | null = (() => {
    if (!openTarget) return null;
    if (openTarget.type === 'finding') {
      const group = visibleFindings.find((finding) => finding.id === openTarget.id);
      return group ? { type: 'finding', group } : null;
    }
    if (openTarget.type === 'duplicates') {
      return duplicateProblems.length > 0
        ? { type: 'duplicates', groups: duplicateProblems }
        : null;
    }
    const warning = candidateMetadataWarnings.find((item, index) =>
      `${metadataKey(item)}:${index}` === openTarget.key);
    return warning ? { type: 'metadata', warning } : null;
  })();

  useEffect(() => {
    if (openTarget && !resolvedTarget) setOpenTarget(null);
  }, [openTarget, resolvedTarget]);

  const openFinding = (group: PresentedCompatibilityFinding) => {
    setOpenTarget({ type: 'finding', id: group.id });
  };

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
      {confirmedConflicts.map((group) => <FindingRow
        key={group.id}
        title={compatibilityFindingTitle(group, t)}
        names={groupModNames(group)}
        short={compatibilityFindingShort(group, t)}
        status={group.presentationStatus}
        kind={group.kind}
        icon={findingIcon(group)}
        onOpen={() => openFinding(group)}
      />)}
    </section>}

    {dependencyInfo.length > 0 && <section className="content-compatibility-review__group" aria-label={t('content.install_compat_group_dependency_info')}>
      <h4>{t('content.install_compat_group_dependency_info')}</h4>
      {dependencyInfo.map((group) => <FindingRow
        key={group.id}
        title={compatibilityFindingTitle(group, t)}
        names={groupModNames(group)}
        short={compatibilityFindingShort(group, t)}
        status={group.presentationStatus}
        kind={group.kind}
        icon={findingIcon(group)}
        onOpen={() => openFinding(group)}
      />)}
    </section>}

    {potentialProblems.length > 0 && <section className="content-compatibility-review__group" aria-label={t('content.install_compat_group_potential')}>
      <h4>{t('content.install_compat_group_potential')}</h4>
      {duplicateProblems.length > 0 && <FindingRow
        title={duplicateAggregateTitle(duplicateProblems.length, t)}
        names={[...new Set(duplicateProblems.flatMap((group) =>
          group.participants.map((mod) => mod.name.trim()).filter(Boolean)))]}
        short={duplicateAggregateShort(t)}
        status="potential"
        kind="duplicate-aggregate"
        icon={<Copy size={14} aria-hidden="true" />}
        testId="duplicates"
        onOpen={() => setOpenTarget({ type: 'duplicates' })}
      />}
      {otherPotentialProblems.map((group) => <FindingRow
        key={group.id}
        title={compatibilityFindingTitle(group, t)}
        names={groupModNames(group)}
        short={compatibilityFindingShort(group, t)}
        status={group.presentationStatus}
        kind={group.kind}
        icon={findingIcon(group)}
        onOpen={() => openFinding(group)}
      />)}
    </section>}

    {unknownProblems.length > 0 && <section className="content-compatibility-review__group content-compatibility-review__group--unknown" aria-label={t('content.install_compat_group_unknown')}>
      <h4>{t('content.install_compat_unknown_heading')}</h4>
      <p className="content-compatibility-review__section-note">
        {t('content.install_compat_unknown_short_reason')}
      </p>
      {unknownProblems.map((group) => <FindingRow
        key={group.id}
        title={compatibilityFindingTitle(group, t)}
        names={groupModNames(group)}
        short={compatibilityFindingShort(group, t)}
        status="unknown"
        kind={group.kind}
        icon={<HelpCircle size={14} aria-hidden="true" />}
        onOpen={() => openFinding(group)}
      />)}
    </section>}

    {candidateMetadataWarnings.length > 0 && <section className="content-compatibility-review__group content-compatibility-review__group--metadata" aria-label={t('content.install_compat_unverified_candidates')}>
      <h4>{t('content.install_compat_unverified_candidates')} ({candidateMetadataWarnings.length})</h4>
      <p className="content-compatibility-review__section-note">
        {t('content.install_compat_metadata_group_note')}
      </p>
      {candidateMetadataWarnings.map((warning, index) => <FindingRow
        key={`${metadataKey(warning)}:${index}`}
        title={metadataWarningTitle(warning, t)}
        names={[]}
        short={metadataWarningShort(warning, t)}
        status="metadata"
        kind="metadata-warning"
        icon={<FileWarning size={14} aria-hidden="true" />}
        testId="compat-metadata-warning"
        onOpen={() => setOpenTarget({ type: 'metadata', key: `${metadataKey(warning)}:${index}` })}
      />)}
    </section>}

    {decision.requiresOverride && <div>
      <label className="content-compatibility-review__override">
        <input data-testid="compat-override" type="checkbox" checked={allowConfirmedConflicts} onChange={(event) => onAllowConfirmedConflictsChange(event.target.checked)} />
        <span>{t('content.install_compat_override')}</span>
      </label>
      <p className="content-compatibility-review__override-warning">{t('content.install_compat_override_warning')}</p>
    </div>}

    <CompatibilityFindingModal
      open={resolvedTarget !== null}
      target={resolvedTarget}
      context={reviewContext}
      onClose={() => setOpenTarget(null)}
    />
  </section>;
}
