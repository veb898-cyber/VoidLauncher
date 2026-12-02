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
