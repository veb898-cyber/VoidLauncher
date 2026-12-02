import type { PreInstallFinding, PreInstallMod } from './installCompatibilityContract';
import { getInstallFindingPolicy } from './installCompatibilityPolicy';

export interface UnknownCompatibilityCause {
  reason: string;
  related: PreInstallMod[];
  requirement: string | null;
}

export interface PresentedCompatibilityFinding extends PreInstallFinding {
  presentationStatus: PreInstallFinding['status'];
  unknownCauses: UnknownCompatibilityCause[];
}

/** Duplicate IDs are a confirmed fact, but the resulting launch problem is a risk. */
export function getPresentationStatus(finding: PreInstallFinding): PreInstallFinding['status'] {
  return getInstallFindingPolicy(finding).presentationStatus;
}

function modKey(mod: PreInstallMod): string {
  return JSON.stringify([mod.role, mod.name, [...mod.versions].sort()]);
}

function participantKey(participants: PreInstallMod[]): string {
  return JSON.stringify(participants.map(modKey).sort());
}

function findingIdentity(finding: PreInstallFinding): string {
  return JSON.stringify({
    status: finding.status,
    kind: finding.kind,
    reason: finding.reason,
    source: finding.source ? modKey(finding.source) : null,
    related: finding.related.map(modKey).sort(),
    participants: participantKey(finding.participants),
    requirement: finding.requirement,
  });
}

/**
 * Groups repeated analyzer output for people. Unknown causes remain distinct
 * inside one mod card, and duplicate-ID findings group only when they name the
 * same participants with the same status.
 */
export function groupPreInstallFindings(findings: PreInstallFinding[]): PresentedCompatibilityFinding[] {
  const groups = new Map<string, PresentedCompatibilityFinding>();

  for (const finding of findings) {
    if (finding.status === 'unknown' && finding.source) {
      const key = JSON.stringify(['unknown', modKey(finding.source)]);
      const cause: UnknownCompatibilityCause = {
        reason: finding.reason,
        related: finding.related,
        requirement: finding.requirement,
      };
      const causeKey = JSON.stringify({
        reason: cause.reason,
        related: cause.related.map(modKey).sort(),
        requirement: cause.requirement,
      });
      const current = groups.get(key);
      if (current) {
        if (!current.unknownCauses.some((item) => JSON.stringify({
          reason: item.reason,
          related: item.related.map(modKey).sort(),
          requirement: item.requirement,
        }) === causeKey)) current.unknownCauses.push(cause);
      } else {
        groups.set(key, { ...finding, presentationStatus: getPresentationStatus(finding), unknownCauses: [cause] });
      }
      continue;
    }

    if (finding.kind === 'duplicate') {
      const key = JSON.stringify(['duplicate', finding.status, participantKey(finding.participants)]);
      const current = groups.get(key);
      if (current) {
        const unique = new Map(current.participants.map((mod) => [modKey(mod), mod]));
        for (const participant of finding.participants) unique.set(modKey(participant), participant);
        current.participants = [...unique.values()];
      } else {
        groups.set(key, { ...finding, presentationStatus: getPresentationStatus(finding), unknownCauses: [] });
      }
      continue;
    }

    const key = findingIdentity(finding);
    if (!groups.has(key)) groups.set(key, { ...finding, presentationStatus: getPresentationStatus(finding), unknownCauses: [] });
  }

  return [...groups.values()];
}
