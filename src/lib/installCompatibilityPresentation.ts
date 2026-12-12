import type { PreInstallFinding, PreInstallMod } from './installCompatibilityContract';
import { getInstallFindingPolicy } from './installCompatibilityPolicy';

export interface PresentedCompatibilityFinding {
  /** Stable presentation key; keeps one compact row tied to the same problem across renders. */
  id: string;
  presentationStatus: PreInstallFinding['status'];
  kind: PreInstallFinding['kind'];
  /** First analyzer reason, kept for compatibility with existing callers. */
  reason: string;
  reasons: string[];
  identifiers: string[];
  source: PreInstallMod | null;
  /** Every source that contributed (potential dependency warnings can merge). */
  sources: PreInstallMod[];
  related: PreInstallMod[];
  participants: PreInstallMod[];
  requirements: string[];
  /** Every raw finding that contributed to this compact entry. */
  findings: PreInstallFinding[];
}

/** Duplicate IDs are a confirmed fact, but the resulting launch problem is a risk. */
export function getPresentationStatus(finding: PreInstallFinding): PreInstallFinding['status'] {
  return getInstallFindingPolicy(finding).presentationStatus;
}

export function modKey(mod: PreInstallMod): string {
  return JSON.stringify([mod.role, mod.name, [...mod.versions].sort()]);
}

function modIdentity(mod: PreInstallMod): string {
  return JSON.stringify([mod.role, mod.name]);
}

function mergeMod(current: PreInstallMod, incoming: PreInstallMod): PreInstallMod {
  const versions = [...new Set([...current.versions, ...incoming.versions])];
  return { ...current, versions };
}

function mergeMods(current: PreInstallMod[], incoming: PreInstallMod[]): PreInstallMod[] {
  const merged = new Map(current.map((mod) => [modIdentity(mod), mod]));
  for (const mod of incoming) {
    const key = modIdentity(mod);
    const existing = merged.get(key);
    merged.set(key, existing ? mergeMod(existing, mod) : { ...mod, versions: [...mod.versions] });
  }
  return [...merged.values()];
}

function uniqueStrings(values: readonly string[]): string[] {
  return [...new Set(values.filter((value) => value.length > 0))];
}

function sortedModKeys(mods: readonly PreInstallMod[]): string[] {
  return mods.map(modKey).sort();
}

function sortedIdentityKeys(mods: readonly PreInstallMod[]): string[] {
  return mods.map(modIdentity).sort();
}

/**
 * Group key is based on the analyzer's real cause, not on the rendered title.
 * Different internal IDs, targets or requirements therefore stay separate.
 */
function groupKey(finding: PreInstallFinding): string {
  const status = getPresentationStatus(finding);
  const source = finding.source ? modIdentity(finding.source) : '';
  const related = sortedIdentityKeys(finding.related).join(',');
  const identifiers = uniqueStrings(finding.identifiers ?? []).sort();

  if (finding.kind === 'duplicate') {
    // The shared internal mod ID is the stable identity of this problem. If an
    // older payload has no identifiers, fall back to the exact participants so
    // unrelated duplicate findings are never merged together.
    return identifiers.length > 0
      ? JSON.stringify(['duplicate', status, identifiers])
      : JSON.stringify(['duplicate', status, 'participants', sortedModKeys(finding.participants)]);
  }
  if (finding.kind === 'missingDependency') {
    // Same source and same stated requirement are the same unresolved
    // dependency. Two different requirements stay separate.
    return JSON.stringify(['missing', status, source, finding.requirement ?? '']);
  }
  if (finding.kind === 'dependency') {
    // One source/target relation is one decision point; repeated analyzer
    // reasons about the same relation become details of the same entry.
    // Potential warnings about the same target (for example many mods that
    // depend on Mod Menu) are one question: is this target version safe?
    if (status === 'potential' && finding.related.length === 1) {
      return JSON.stringify([
        'dependency_potential_target',
        status,
        modIdentity(finding.related[0]),
      ]);
    }
    return JSON.stringify(['dependency', status, source, related]);
  }
  if (finding.kind === 'incompatibility') {
    return JSON.stringify(['incompatibility', status, source, related]);
  }
  if (finding.kind === 'loader') {
    // Loader checks all concern the same mod/loader decision.
    return JSON.stringify(['loader', status, source]);
  }
  if (status === 'unknown') {
    // Unknown causes for one mod are one "could not check" entry.
    return JSON.stringify(['unknown', finding.kind, source]);
  }
  return JSON.stringify([
    finding.kind,
    status,
    finding.reason,
    source,
    related,
    finding.requirement ?? '',
  ]);
}

export function groupPreInstallFindings(findings: PreInstallFinding[]): PresentedCompatibilityFinding[] {
  const groups = new Map<string, PresentedCompatibilityFinding>();

  for (const finding of findings) {
    const key = groupKey(finding);
    const current = groups.get(key);
    if (!current) {
      groups.set(key, {
        id: key,
        presentationStatus: getPresentationStatus(finding),
        kind: finding.kind,
        reason: finding.reason,
        reasons: [finding.reason],
        identifiers: uniqueStrings(finding.identifiers ?? []),
        source: finding.source ? { ...finding.source, versions: [...finding.source.versions] } : null,
        sources: finding.source ? [{ ...finding.source, versions: [...finding.source.versions] }] : [],
        related: finding.related.map((mod) => ({ ...mod, versions: [...mod.versions] })),
        participants: finding.participants.map((mod) => ({ ...mod, versions: [...mod.versions] })),
        requirements: finding.requirement ? [finding.requirement] : [],
        findings: [finding],
      });
      continue;
    }

    current.reasons = uniqueStrings([...current.reasons, finding.reason]);
    current.identifiers = uniqueStrings([...current.identifiers, ...(finding.identifiers ?? [])]);
    current.requirements = uniqueStrings([
      ...current.requirements,
      ...(finding.requirement ? [finding.requirement] : []),
    ]);
    current.related = mergeMods(current.related, finding.related);
    current.participants = mergeMods(current.participants, finding.participants);
    if (finding.source) {
      current.sources = mergeMods(current.sources, [finding.source]);
      current.source ??= { ...finding.source };
    }
    current.findings.push(finding);
  }

  return [...groups.values()];
}

/**
 * A "could not verify" entry whose only mod is the updated root itself gives
 * the user no cross-mod information. The status card already says the review
 * is incomplete; candidate file warnings stay in the additional details.
 */
export function isLowValueCandidateUnknown(group: PresentedCompatibilityFinding): boolean {
  return group.presentationStatus === 'unknown'
    && group.source?.role === 'candidate'
    && group.related.length === 0
    && group.participants.length === 0;
}

/** Unknown groups that help the user understand a real cross-mod check gap. */
export function usefulUnknownFindings(
  findings: readonly PresentedCompatibilityFinding[],
): PresentedCompatibilityFinding[] {
  return findings.filter((finding) =>
    finding.presentationStatus === 'unknown' && !isLowValueCandidateUnknown(finding));
}

/** Every readable name involved in a group, in stable first-seen order. */
export function groupModNames(group: PresentedCompatibilityFinding): string[] {
  const mods = group.kind === 'duplicate'
    ? group.participants
    : [...group.sources, ...group.related];
  return [...new Set(mods.map((mod) => mod.name.trim()).filter(Boolean))];
}
