import type { CandidateMetadataWarning, PreInstallMod } from './installCompatibilityContract';
import type { PresentedCompatibilityFinding } from './installCompatibilityPresentation';
import type { MessageKey } from './i18n/en';

export type CompatibilityTranslate = (
  key: MessageKey,
  vars?: Record<string, string | number>,
) => string;

export interface CompatibilityReviewUpdate {
  name: string;
  oldVersion: string;
  newVersion: string;
}

export interface CompatibilityReviewContext {
  mode: 'install' | 'update';
  updates?: readonly CompatibilityReviewUpdate[];
}

export type CompatibilityExplanationTarget =
  | { type: 'finding'; group: PresentedCompatibilityFinding }
  | { type: 'duplicates'; groups: PresentedCompatibilityFinding[] }
  | { type: 'metadata'; warning: CandidateMetadataWarning };

export type CompatibilityExplanationStatus =
  | 'confirmed'
  | 'potential'
  | 'unknown'
  | 'metadata';

export interface CompatibilityExplanationMod {
  key: string;
  name: string;
  versions: string[];
  roles: string[];
  change: string | null;
}

export interface CompatibilityExplanation {
  title: string;
  status: CompatibilityExplanationStatus;
  statusLabel: string;
  statusNote: string;
  contextLabel: string;
  found: string[];
  mods: CompatibilityExplanationMod[];
  why: string[];
  actions: string[];
}

const exactUnknownReasonKeys: Record<string, MessageKey> = {
  metadata_unavailable: 'content.install_compat_unknown_reason_metadata_unavailable',
  metadata_incomplete: 'content.install_compat_unknown_reason_metadata_incomplete',
  mod_identity_unknown: 'content.install_compat_unknown_reason_mod_identity_unknown',
  loader_compatibility_unknown: 'content.install_compat_unknown_reason_loader_compatibility_unknown',
  dependency_side_unknown: 'content.install_compat_unknown_reason_dependency_side_unknown',
  dependency_kind_unknown: 'content.install_compat_unknown_reason_dependency_kind_unknown',
  environment_version_unknown: 'content.install_compat_unknown_reason_environment_version_unknown',
  incompatibility_unverified: 'content.install_compat_unknown_reason_incompatibility_unverified',
  dependency_version_unknown: 'content.install_compat_unknown_reason_dependency_version_unknown',
  dependency_version_unverified: 'content.install_compat_unknown_reason_dependency_version_unverified',
  no_compatible_version: 'content.install_compat_unknown_reason_no_compatible_version',
  unavailable: 'content.install_compat_unknown_reason_unavailable',
};

/** Translate one analyzer reason into a user-facing explanation, never raw. */
export function unknownReasonKey(reason: string): MessageKey {
  const exact = exactUnknownReasonKeys[reason];
  if (exact) return exact;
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

function sourceName(group: PresentedCompatibilityFinding, t: CompatibilityTranslate): string {
  return group.source?.name.trim() || t('content.install_compat_unknown_mod');
}

/** Shared compact-row and modal title for one grouped finding. */
export function compatibilityFindingTitle(
  group: PresentedCompatibilityFinding,
  t: CompatibilityTranslate,
): string {
  if (group.presentationStatus === 'unknown') {
    return t('content.install_compat_title_unknown', { name: sourceName(group, t) });
  }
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
      return t(`content.install_compat_kind_${group.kind}` as MessageKey);
  }
}

/** Shared compact-row secondary text for one grouped finding. */
export function compatibilityFindingShort(
  group: PresentedCompatibilityFinding,
  t: CompatibilityTranslate,
): string | null {
  if (group.presentationStatus === 'unknown') {
    return t(unknownReasonKey(group.reason));
  }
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
    case 'missingDependency': {
      const source = group.source?.name.trim();
      if (!source) return null;
      return t(group.presentationStatus === 'potential'
        ? 'content.install_compat_missing_dependency_potential_short'
        : 'content.install_compat_missing_dependency_short', { source });
    }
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

export function duplicateAggregateTitle(
  count: number,
  t: CompatibilityTranslate,
): string {
  return t('content.install_compat_duplicate_aggregate_title', { count: String(count) });
}

export function duplicateAggregateShort(t: CompatibilityTranslate): string {
  return t('content.install_compat_duplicate_aggregate_short');
}

export function metadataWarningDisplayName(
  warning: CandidateMetadataWarning,
  t: CompatibilityTranslate,
): string {
  const name = warning.candidateName.trim() || t('content.install_compat_unknown_mod');
  const version = warning.candidateVersion?.trim();
  return version ? `${name} (${version})` : name;
}

export function metadataWarningTitle(
  warning: CandidateMetadataWarning,
  t: CompatibilityTranslate,
): string {
  return t('content.install_compat_modal_metadata_title', {
    name: metadataWarningDisplayName(warning, t),
  });
}

export function metadataWarningShort(
  warning: CandidateMetadataWarning,
  t: CompatibilityTranslate,
): string {
  return t(`content.install_compat_metadata_${warning.issue}` as MessageKey);
}

/**
 * Match a candidate to one reviewed update. The pre-install DTO exposes no
 * project identity, so the strongest available key is the display name plus
 * the candidate's version label (the update review passes `newVersion` as that
 * label). If several updates share both, stay silent instead of showing a
 * potentially wrong old/new pair.
 */
function findUpdate(
  name: string,
  versions: readonly string[],
  context: CompatibilityReviewContext,
): CompatibilityReviewUpdate | null {
  if (context.mode !== 'update' || !context.updates) return null;
  const wanted = name.trim().toLocaleLowerCase();
  if (!wanted) return null;
  const knownVersions = new Set(versions.map((version) => version.trim()).filter(Boolean));
  if (knownVersions.size === 0) return null;
  const matches = context.updates.filter((update) =>
    update.name.trim().toLocaleLowerCase() === wanted
    && knownVersions.has(update.newVersion.trim()));
  return matches.length === 1 ? matches[0] : null;
}

function roleLabel(
  role: PreInstallMod['role'],
  context: CompatibilityReviewContext,
  t: CompatibilityTranslate,
): string {
  if (role === 'candidate') {
    return t(context.mode === 'update'
      ? 'content.install_compat_modal_role_candidate_update'
      : 'content.install_compat_modal_role_candidate_install');
  }
  if (role === 'dependency') return t('content.install_compat_modal_role_dependency');
  return t(context.mode === 'update'
    ? 'content.install_compat_modal_role_installed_update'
    : 'content.install_compat_modal_role_installed_install');
}

/** One readable row per affected mod, with distinct roles and update versions. */
function buildMods(
  mods: readonly PreInstallMod[],
  context: CompatibilityReviewContext,
  t: CompatibilityTranslate,
): CompatibilityExplanationMod[] {
  const merged = new Map<string, { name: string; role: PreInstallMod['role']; versions: Set<string> }>();
  for (const mod of mods) {
    const name = mod.name.trim() || t('content.install_compat_unknown_mod');
    const key = JSON.stringify([mod.role, name.toLocaleLowerCase()]);
    const current = merged.get(key) ?? { name, role: mod.role, versions: new Set<string>() };
    for (const version of mod.versions) {
      if (version.trim()) current.versions.add(version);
    }
    merged.set(key, current);
  }

  return [...merged.values()].map(({ name, role, versions }) => {
    const versionList = [...versions];
    const update = role === 'candidate' ? findUpdate(name, versionList, context) : null;
    return {
      key: JSON.stringify([role, name]),
      name,
      versions: versionList,
      roles: [roleLabel(role, context, t)],
      change: update
        ? t('content.install_compat_modal_update_change', {
          old: update.oldVersion.trim() || t('content.install_compat_modal_unknown_version'),
          new: update.newVersion.trim() || versionList[0] || t('content.install_compat_modal_unknown_version'),
        })
        : null,
    };
  });
}

function modsForFinding(group: PresentedCompatibilityFinding): readonly PreInstallMod[] {
  if (group.kind === 'duplicate') return group.participants;
  if (group.kind === 'missingDependency') {
    return group.source ? [group.source] : group.participants;
  }
  const mods = [...group.sources, ...group.related];
  if (mods.length === 0 && group.source) mods.push(group.source);
  return mods;
}

function incompatibleTargets(group: PresentedCompatibilityFinding): string {
  return group.related.map((mod) => mod.name).join(', ');
}

function incompatibilityFound(
  group: PresentedCompatibilityFinding,
  t: CompatibilityTranslate,
): string {
  const source = sourceName(group, t);
  const targets = incompatibleTargets(group);
  const potential = group.presentationStatus === 'potential';
  if (potential) {
    return t('content.install_compat_modal_incompatibility_found_potential', { source, target: targets });
  }
  const sourceIsCandidate = group.source?.role === 'candidate';
  const sourceIsInstalled = group.source?.role === 'installed';
  const allRelatedCandidates = group.related.every((mod) => mod.role === 'candidate');
  const allRelatedInstalled = group.related.every((mod) => mod.role === 'installed');
  if (sourceIsCandidate && allRelatedInstalled) {
    return t('content.install_compat_modal_incompatibility_found_installed', { source, target: targets });
  }
  if (sourceIsInstalled && allRelatedCandidates) {
    return t('content.install_compat_modal_incompatibility_found_installed_source', { source, target: targets });
  }
  if (sourceIsCandidate && allRelatedCandidates) {
    return t('content.install_compat_modal_incompatibility_found_selected', { source, target: targets });
  }
  return t('content.install_compat_modal_incompatibility_found_mixed', { source, target: targets });
}

interface FindingCopy {
  found: string[];
  why: string[];
  actions: string[];
}

function duplicateCopy(
  groups: readonly PresentedCompatibilityFinding[],
  t: CompatibilityTranslate,
): FindingCopy {
  return {
    found: [
      t('content.install_compat_modal_duplicate_found'),
      ...(groups.length > 1
        ? [t('content.install_compat_modal_duplicate_groups', { count: String(groups.length) })]
        : []),
    ],
    why: [t('content.install_compat_modal_duplicate_why')],
    actions: [t('content.install_compat_modal_duplicate_action')],
  };
}

function dependencyCopy(
  group: PresentedCompatibilityFinding,
  t: CompatibilityTranslate,
): FindingCopy {
  const source = sourceName(group, t);
  const target = group.related[0];
  const targetName = target?.name.trim() || t('content.install_compat_unknown_mod');
  const required = group.requirements[0] || t('content.install_compat_unknown_version');
  const available = target
    ? target.versions.filter(Boolean).join(', ') || t('content.install_compat_unknown_version')
    : t('content.install_compat_unknown_version');
  const potential = group.presentationStatus === 'potential';

  if (group.reason === 'recommended_dependency_missing') {
    return {
      found: [t('content.install_compat_modal_dependency_found_recommended', { source, target: targetName })],
      why: [t('content.install_compat_modal_dependency_why_recommended')],
      actions: [t('content.install_compat_modal_dependency_action_recommended', { target: targetName })],
    };
  }

  if (group.reason === 'dependency_disabled') {
    return {
      found: [t('content.install_compat_modal_dependency_found_disabled', { source, target: targetName })],
      why: [t('content.install_compat_modal_dependency_why_disabled')],
      actions: [t('content.install_compat_modal_dependency_action_disabled', {
        source,
        target: targetName,
      })],
    };
  }

  const selected = target?.role === 'candidate';
  const foundKey = potential
    ? selected
      ? 'content.install_compat_modal_dependency_found_potential_selected'
      : 'content.install_compat_modal_dependency_found_potential_installed'
    : selected
      ? 'content.install_compat_modal_dependency_found_selected'
      : 'content.install_compat_modal_dependency_found_installed';
  const action = potential
    ? t('content.install_compat_modal_dependency_action_verify')
    : selected
      ? t('content.install_compat_modal_dependency_action_selected', { source, target: targetName })
      : t('content.install_compat_modal_dependency_action_installed', {
        source,
        target: targetName,
        required,
      });

  return {
    found: [t(foundKey, { source, target: targetName, required, installed: available })],
    why: [t(potential
      ? 'content.install_compat_modal_dependency_why_potential'
      : 'content.install_compat_modal_dependency_why_confirmed')],
    actions: [action],
  };
}

function missingDependencyCopy(
  group: PresentedCompatibilityFinding,
  t: CompatibilityTranslate,
): FindingCopy {
  const source = sourceName(group, t);
  const potential = group.presentationStatus === 'potential';
  if (potential) {
    return {
      found: [t('content.install_compat_modal_missing_found_potential', { source })],
      why: [t('content.install_compat_modal_missing_why_potential')],
      actions: [t('content.install_compat_modal_missing_action_potential')],
    };
  }
  return {
    found: [t('content.install_compat_modal_missing_found_confirmed', { source })],
    why: [
      t('content.install_compat_modal_missing_why_confirmed'),
      t('content.install_compat_modal_missing_found_unknown_name', { source }),
    ],
    actions: [t('content.install_compat_modal_missing_action_unknown_name', { source })],
  };
}

function incompatibilityCopy(
  group: PresentedCompatibilityFinding,
  t: CompatibilityTranslate,
): FindingCopy {
  const potential = group.presentationStatus === 'potential';
  const declaredWarning = group.reason === 'declared_conflict';
  const source = sourceName(group, t);
  const target = incompatibleTargets(group);
  return {
    found: [declaredWarning
      ? t('content.install_compat_modal_incompatibility_found_declared_conflict', { source, target })
      : incompatibilityFound(group, t)],
    why: [t(declaredWarning
      ? 'content.install_compat_modal_incompatibility_why_declared_conflict'
      : potential
        ? 'content.install_compat_modal_incompatibility_why_potential'
        : 'content.install_compat_modal_incompatibility_why_confirmed')],
    actions: [t(potential
      ? 'content.install_compat_modal_incompatibility_action_potential'
      : 'content.install_compat_modal_incompatibility_action_confirmed')],
  };
}

function loaderCopy(
  group: PresentedCompatibilityFinding,
  t: CompatibilityTranslate,
): FindingCopy {
  const potential = group.presentationStatus === 'potential';
  return {
    found: [t(potential
      ? 'content.install_compat_modal_loader_found_potential'
      : 'content.install_compat_modal_loader_found_confirmed')],
    why: [t('content.install_compat_modal_loader_why')],
    actions: [t('content.install_compat_modal_loader_action')],
  };
}

function unknownCopy(
  group: PresentedCompatibilityFinding,
  t: CompatibilityTranslate,
): FindingCopy {
  const reasons = [...new Set(
    (group.reasons.length > 0 ? group.reasons : [group.reason]).map(unknownReasonKey),
  )];
  return {
    found: [t(group.kind === 'metadata'
      ? 'content.install_compat_modal_mod_check_found'
      : 'content.install_compat_modal_unknown_found')],
    why: reasons.length > 0 ? reasons.map((key) => t(key)) : [t('content.install_compat_modal_unknown_why')],
    actions: [t('content.install_compat_modal_unknown_action')],
  };
}

function otherCopy(
  t: CompatibilityTranslate,
): FindingCopy {
  return {
    found: [t('content.install_compat_modal_other_found')],
    why: [t('content.install_compat_modal_fallback_why')],
    actions: [t('content.install_compat_modal_other_action')],
  };
}

function findingCopy(
  group: PresentedCompatibilityFinding,
  t: CompatibilityTranslate,
): FindingCopy {
  if (group.presentationStatus === 'unknown') return unknownCopy(group, t);
  switch (group.kind) {
    case 'duplicate':
      return duplicateCopy([group], t);
    case 'dependency':
      return dependencyCopy(group, t);
    case 'missingDependency':
      return missingDependencyCopy(group, t);
    case 'incompatibility':
      return incompatibilityCopy(group, t);
    case 'loader':
      return loaderCopy(group, t);
    case 'metadata':
      return unknownCopy(group, t);
    default:
      return otherCopy(t);
  }
}

function statusCopy(
  status: CompatibilityExplanationStatus,
  t: CompatibilityTranslate,
): { label: string; note: string } {
  switch (status) {
    case 'confirmed':
      return {
        label: t('content.install_compat_modal_status_confirmed'),
        note: t('content.install_compat_modal_note_confirmed'),
      };
    case 'potential':
      return {
        label: t('content.install_compat_modal_status_potential'),
        note: t('content.install_compat_modal_note_potential'),
      };
    case 'unknown':
      return {
        label: t('content.install_compat_modal_status_unknown'),
        note: t('content.install_compat_modal_note_unknown'),
      };
    case 'metadata':
      return {
        label: t('content.install_compat_modal_status_metadata'),
        note: t('content.install_compat_modal_note_metadata'),
      };
  }
}

function metadataCopy(
  warning: CandidateMetadataWarning,
  t: CompatibilityTranslate,
): FindingCopy {
  const issue = warning.issue;
  return {
    found: [metadataWarningShort(warning, t)],
    why: [t('content.install_compat_modal_metadata_why')],
    actions: [t(`content.install_compat_modal_metadata_action_${issue}` as MessageKey)],
  };
}

export function buildCompatibilityExplanation(
  target: CompatibilityExplanationTarget,
  context: CompatibilityReviewContext,
  t: CompatibilityTranslate,
): CompatibilityExplanation {
  if (target.type === 'metadata') {
    const status = statusCopy('metadata', t);
    const copy = metadataCopy(target.warning, t);
    return {
      title: metadataWarningTitle(target.warning, t),
      status: 'metadata',
      statusLabel: status.label,
      statusNote: status.note,
      contextLabel: t(context.mode === 'update'
        ? 'content.install_compat_modal_context_update'
        : 'content.install_compat_modal_context_install'),
      ...copy,
      mods: [{
        key: 'metadata-warning',
        name: target.warning.candidateName.trim() || t('content.install_compat_unknown_mod'),
        versions: target.warning.candidateVersion ? [target.warning.candidateVersion] : [],
        roles: [t('content.install_compat_modal_role_selected_file')],
        change: null,
      }],
    };
  }

  if (target.type === 'duplicates') {
    const status = statusCopy('potential', t);
    const copy = duplicateCopy(target.groups, t);
    const participants = target.groups.flatMap((group) => group.participants);
    return {
      title: duplicateAggregateTitle(target.groups.length, t),
      status: 'potential',
      statusLabel: status.label,
      statusNote: status.note,
      contextLabel: t(context.mode === 'update'
        ? 'content.install_compat_modal_context_update'
        : 'content.install_compat_modal_context_install'),
      ...copy,
      mods: buildMods(participants, context, t),
    };
  }

  const group = target.group;
  const status: CompatibilityExplanationStatus = group.presentationStatus;
  const statusText = statusCopy(status, t);
  return {
    title: compatibilityFindingTitle(group, t),
    status,
    statusLabel: statusText.label,
    statusNote: statusText.note,
    contextLabel: t(context.mode === 'update'
      ? 'content.install_compat_modal_context_update'
      : 'content.install_compat_modal_context_install'),
    ...findingCopy(group, t),
    mods: buildMods(modsForFinding(group), context, t),
  };
}
