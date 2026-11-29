export type InstallFindingStatus = 'confirmed' | 'potential' | 'unknown';

export interface InstallFindingLike {
  status: InstallFindingStatus;
}

/** Only a completed review can authorize the existing install transaction. */
export function canInstallAfterCompatibilityReview(
  findings: readonly InstallFindingLike[] | null,
  analysisBusy: boolean,
  hasSnapshot: boolean,
  allowConfirmed: boolean,
): boolean {
  if (analysisBusy || !findings || !hasSnapshot) return false;
  return allowConfirmed || !findings.some((finding) => finding.status === 'confirmed');
}
