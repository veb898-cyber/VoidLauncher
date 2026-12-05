export type InstallCompatibilityStatus = 'confirmed' | 'potential' | 'unknown';

export type CandidateMetadataIssue =
  | 'invalidPlanMetadata'
  | 'providerLookupFailed'
  | 'candidateUnavailable'
  | 'invalidChecksum'
  | 'downloadOrChecksumFailed'
  | 'cacheUnavailable'
  | 'cachePublishFailed';

export interface InstallCompatibilityFinding {
  code: string;
  status: InstallCompatibilityStatus;
  source: string;
  basis: string;
  explanation: string;
  affectedFiles: string[];
  affectedModIds: string[];
}

export interface CandidateMetadataWarning {
  candidateName: string;
  candidateVersion?: string | null;
  issue: CandidateMetadataIssue;
}

export type PreInstallFindingKind = 'duplicate' | 'dependency' | 'missingDependency' | 'incompatibility' | 'loader' | 'metadata' | 'other';
export interface PreInstallMod {
  name: string;
  role: 'candidate' | 'dependency' | 'installed';
  versions: string[];
}
export interface PreInstallFinding {
  status: InstallCompatibilityStatus;
  kind: PreInstallFindingKind;
  /** Stable analyzer reason code; presentation-only and never displayed raw. */
  reason: string;
  source: PreInstallMod | null;
  related: PreInstallMod[];
  participants: PreInstallMod[];
  /**
   * Stable analyzer identifiers (for example a shared internal mod ID). Used
   * only to group repeated entries; never rendered. Older payloads omit it.
   */
  identifiers?: string[];
  requirement: string | null;
}

export interface InstallCompatibility {
  report: {
    complete: boolean;
    filesAnalyzed: number;
    findings: InstallCompatibilityFinding[];
  };
  snapshotFingerprint: string;
  candidateMetadataWarnings: CandidateMetadataWarning[];
  preInstallFindings: PreInstallFinding[];
  /** Completeness of the selected batch, independent of installed-only gaps. */
  preInstallComplete: boolean;
}

const metadataIssues = new Set<CandidateMetadataIssue>([
  'invalidPlanMetadata',
  'providerLookupFailed',
  'candidateUnavailable',
  'invalidChecksum',
  'downloadOrChecksumFailed',
  'cacheUnavailable',
  'cachePublishFailed',
]);
const preInstallKinds = new Set<PreInstallFindingKind>(['duplicate', 'dependency', 'missingDependency', 'incompatibility', 'loader', 'metadata', 'other']);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function requireString(value: unknown, path: string): string {
  if (typeof value !== 'string') throw new Error(`Invalid compatibility response: ${path} must be a string.`);
  return value;
}

function requireStringArray(value: unknown, path: string): string[] {
  if (!Array.isArray(value) || !value.every((item) => typeof item === 'string')) {
    throw new Error(`Invalid compatibility response: ${path} must be an array of strings.`);
  }
  return value;
}

/** Validate the Tauri DTO at the IPC boundary; malformed data stays an error. */
export function parseInstallCompatibility(value: unknown): InstallCompatibility {
  if (!isRecord(value)) throw new Error('Invalid compatibility response: expected an object.');
  if (!isRecord(value.report)) throw new Error('Invalid compatibility response: report must be an object.');

  const report = value.report;
  if (typeof report.complete !== 'boolean') {
    throw new Error('Invalid compatibility response: report.complete must be a boolean.');
  }
  if (typeof report.filesAnalyzed !== 'number' || !Number.isInteger(report.filesAnalyzed) || report.filesAnalyzed < 0) {
    throw new Error('Invalid compatibility response: report.filesAnalyzed must be a non-negative integer.');
  }
  if (!Array.isArray(report.findings)) {
    throw new Error('Invalid compatibility response: report.findings must be an array.');
  }

  const findings = report.findings.map((finding, index): InstallCompatibilityFinding => {
    const path = `report.findings[${index}]`;
    if (!isRecord(finding)) throw new Error(`Invalid compatibility response: ${path} must be an object.`);
    if (finding.status !== 'confirmed' && finding.status !== 'potential' && finding.status !== 'unknown') {
      throw new Error(`Invalid compatibility response: ${path}.status is unsupported.`);
    }
    return {
      code: requireString(finding.code, `${path}.code`),
      status: finding.status,
      source: requireString(finding.source, `${path}.source`),
      basis: requireString(finding.basis, `${path}.basis`),
      explanation: requireString(finding.explanation, `${path}.explanation`),
      affectedFiles: requireStringArray(finding.affectedFiles, `${path}.affectedFiles`),
      affectedModIds: requireStringArray(finding.affectedModIds, `${path}.affectedModIds`),
    };
  });

  if (typeof value.snapshotFingerprint !== 'string' || value.snapshotFingerprint.length === 0) {
    throw new Error('Invalid compatibility response: snapshotFingerprint is missing or empty.');
  }
  if (!Array.isArray(value.candidateMetadataWarnings)) {
    throw new Error('Invalid compatibility response: candidateMetadataWarnings must be an array.');
  }
  const candidateMetadataWarnings = value.candidateMetadataWarnings.map((warning, index) => {
    const path = `candidateMetadataWarnings[${index}]`;
    if (!isRecord(warning)) throw new Error(`Invalid compatibility response: ${path} must be an object.`);
    if (typeof warning.issue !== 'string' || !metadataIssues.has(warning.issue as CandidateMetadataIssue)) {
      throw new Error(`Invalid compatibility response: ${path}.issue is unsupported.`);
    }
    return {
      candidateName: requireString(warning.candidateName, `${path}.candidateName`),
      candidateVersion: warning.candidateVersion == null ? null : requireString(warning.candidateVersion, `${path}.candidateVersion`),
      issue: warning.issue as CandidateMetadataIssue,
    };
  });

  if (!Array.isArray(value.preInstallFindings)) {
    throw new Error('Invalid compatibility response: preInstallFindings must be an array.');
  }
  const parseMod = (item: unknown, path: string): PreInstallMod => {
    if (!isRecord(item)) throw new Error(`Invalid compatibility response: ${path} must be an object.`);
    if (item.role !== 'candidate' && item.role !== 'dependency' && item.role !== 'installed') throw new Error(`Invalid compatibility response: ${path}.role is unsupported.`);
    return {
      name: requireString(item.name, `${path}.name`),
      role: item.role,
      versions: requireStringArray(item.versions, `${path}.versions`),
    };
  };
  const preInstallFindings = value.preInstallFindings.map((item, index): PreInstallFinding => {
    const path = `preInstallFindings[${index}]`;
    if (!isRecord(item)) throw new Error(`Invalid compatibility response: ${path} must be an object.`);
    if (item.status !== 'confirmed' && item.status !== 'potential' && item.status !== 'unknown') throw new Error(`Invalid compatibility response: ${path}.status is unsupported.`);
    if (typeof item.kind !== 'string' || !preInstallKinds.has(item.kind as PreInstallFindingKind)) throw new Error(`Invalid compatibility response: ${path}.kind is unsupported.`);
    if (item.source !== null && item.source !== undefined && !isRecord(item.source)) throw new Error(`Invalid compatibility response: ${path}.source is invalid.`);
    if (!Array.isArray(item.related) || !Array.isArray(item.participants)) throw new Error(`Invalid compatibility response: ${path} participant lists are invalid.`);
    return {
      status: item.status,
      kind: item.kind as PreInstallFindingKind,
      reason: requireString(item.reason, `${path}.reason`),
      source: item.source == null ? null : parseMod(item.source, `${path}.source`),
      related: item.related.map((mod, modIndex) => parseMod(mod, `${path}.related[${modIndex}]`)),
      participants: item.participants.map((mod, modIndex) => parseMod(mod, `${path}.participants[${modIndex}]`)),
      identifiers: item.identifiers == null ? [] : requireStringArray(item.identifiers, `${path}.identifiers`),
      requirement: item.requirement == null ? null : requireString(item.requirement, `${path}.requirement`),
    };
  });

  if (typeof value.preInstallComplete !== 'boolean') {
    throw new Error('Invalid compatibility response: preInstallComplete must be a boolean.');
  }

  return {
    report: {
      complete: report.complete,
      filesAnalyzed: report.filesAnalyzed,
      findings,
    },
    snapshotFingerprint: value.snapshotFingerprint,
    candidateMetadataWarnings,
    preInstallFindings,
    preInstallComplete: value.preInstallComplete,
  };
}

export function validateInstallCompatibility(value: unknown):
  | { ok: true; value: InstallCompatibility }
  | { ok: false; error: string } {
  try {
    return { ok: true, value: parseInstallCompatibility(value) };
  } catch (error) {
    return {
      ok: false,
      error: error instanceof Error ? error.message : String(error),
    };
  }
}
