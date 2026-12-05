import { getInstallReviewDecision, type InstallPolicyFinding } from './installCompatibilityPolicy';

export type InstallFindingStatus = InstallPolicyFinding['status'];
export type InstallFindingLike = InstallPolicyFinding;

/**
 * Only a completed review can authorize the existing install transaction.
 * `findings` must be the candidate-related pre-install findings: findings the
 * analyzer reports for installed files alone never block a new install.
 */
export function canInstallAfterCompatibilityReview(
  findings: readonly InstallFindingLike[] | null,
  analysisBusy: boolean,
  hasSnapshot: boolean,
  allowConfirmed: boolean,
): boolean {
  if (analysisBusy || !findings || !hasSnapshot) return false;
  const decision = getInstallReviewDecision(findings, false);
  return allowConfirmed || !decision.requiresOverride;
}
