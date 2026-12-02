import { getInstallFindingPolicy, type InstallPolicyFinding } from './installCompatibilityPolicy';

export type InstallFindingStatus = InstallPolicyFinding['status'];
export type InstallFindingLike = InstallPolicyFinding;

/** Only a completed review can authorize the existing install transaction. */
export function canInstallAfterCompatibilityReview(
  findings: readonly InstallFindingLike[] | null,
  analysisBusy: boolean,
  hasSnapshot: boolean,
  allowConfirmed: boolean,
): boolean {
  if (analysisBusy || !findings || !hasSnapshot) return false;
  return allowConfirmed || !findings.some((finding) => getInstallFindingPolicy(finding).requiresOverride);
}
