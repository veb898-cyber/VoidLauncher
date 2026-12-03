import type { InstallCompatibilityStatus } from './installCompatibilityContract';

export interface InstallPolicyFinding {
  status: InstallCompatibilityStatus;
  code?: string;
  reason?: string;
}

export interface InstallFindingPolicy {
  presentationStatus: InstallCompatibilityStatus;
  requiresOverride: boolean;
}

/** Keep the analyzer's finding status intact while deriving user-facing risk and authorization. */
export function getInstallFindingPolicy(finding: InstallPolicyFinding): InstallFindingPolicy {
  const isDuplicateId = finding.code === 'duplicate_mod_id' || finding.reason === 'duplicate_mod_id';
  const presentationStatus = isDuplicateId && finding.status === 'confirmed'
    ? 'potential'
    : finding.status;
  const requiresOverride = presentationStatus === 'confirmed';

  return { presentationStatus, requiresOverride };
}

export type InstallReviewStatus = 'confirmed' | 'potential' | 'incomplete' | 'clear';

export interface InstallReviewDecision {
  status: InstallReviewStatus;
  requiresOverride: boolean;
  hasPotential: boolean;
  hasUnknown: boolean;
}

/**
 * Single source of truth for the pre-install review card and the install gate.
 * Only findings that involve the reviewed candidates take part: findings the
 * analyzer reports for already-installed files alone (a disabled mod, an old
 * conflict between installed mods) are not part of this review and must never
 * change its headline, its override or the install authorization.
 */
export function getInstallReviewDecision(
  findings: readonly InstallPolicyFinding[],
  analysisIncomplete: boolean,
): InstallReviewDecision {
  let requiresOverride = false;
  let hasPotential = false;
  let hasUnknown = false;
  for (const finding of findings) {
    const policy = getInstallFindingPolicy(finding);
    if (policy.requiresOverride) requiresOverride = true;
    if (policy.presentationStatus === 'potential') hasPotential = true;
    if (policy.presentationStatus === 'unknown') hasUnknown = true;
  }

  const status: InstallReviewStatus = requiresOverride
    ? 'confirmed'
    : hasPotential
      ? 'potential'
      : analysisIncomplete || hasUnknown
        ? 'incomplete'
        : 'clear';

  return { status, requiresOverride, hasPotential, hasUnknown };
}
