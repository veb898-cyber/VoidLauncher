import { describe, expect, it } from 'vitest';
import { canInstallAfterCompatibilityReview } from './installCompatibility';
import { getInstallFindingPolicy, getInstallReviewDecision } from './installCompatibilityPolicy';
import { getPresentationStatus } from './installCompatibilityPresentation';
import type { PreInstallFinding, PreInstallMod } from './installCompatibilityContract';

const duplicateReportFinding = { status: 'confirmed' as const, code: 'duplicate_mod_id' };
const confirmedVersionConflict = { status: 'confirmed' as const, code: 'dependency_version_mismatch' };
const duplicatePreInstallFinding = {
  status: 'confirmed' as const,
  reason: 'duplicate_mod_id',
  kind: 'duplicate' as const,
  source: null,
  related: [],
  participants: [],
  requirement: null,
};
const confirmedPreInstallConflict = {
  status: 'confirmed' as const,
  reason: 'dependency_version_mismatch',
  kind: 'dependency' as const,
  source: null,
  related: [],
  participants: [],
  requirement: null,
};

describe('canInstallAfterCompatibilityReview', () => {
  it('allows potential and unknown findings after a snapshot-backed review', () => {
    expect(canInstallAfterCompatibilityReview(
      [{ status: 'potential' }, { status: 'unknown' }], false, true, false,
    )).toBe(true);
  });

  it('allows a confirmed duplicate ID without requiring a confirmed override', () => {
    expect(getInstallFindingPolicy(duplicateReportFinding)).toEqual({
      presentationStatus: 'potential',
      requiresOverride: false,
    });
    expect(canInstallAfterCompatibilityReview([duplicateReportFinding], false, true, false)).toBe(true);
  });

  it('still requires an explicit override for a confirmed version conflict', () => {
    expect(getInstallFindingPolicy(confirmedVersionConflict).presentationStatus).toBe('confirmed');
    expect(getInstallFindingPolicy(confirmedVersionConflict).requiresOverride).toBe(true);
    expect(canInstallAfterCompatibilityReview([confirmedVersionConflict], false, true, false)).toBe(false);
    expect(canInstallAfterCompatibilityReview([confirmedVersionConflict], false, true, true)).toBe(true);
    expect(canInstallAfterCompatibilityReview([confirmedPreInstallConflict], false, true, false)).toBe(false);
  });

  it('allows duplicates but blocks a mixed set until the real confirmed conflict is overridden', () => {
    const findings = [duplicateReportFinding, confirmedVersionConflict];

    expect(canInstallAfterCompatibilityReview(findings, false, true, false)).toBe(false);
    expect(canInstallAfterCompatibilityReview(findings, false, true, true)).toBe(true);
  });

  it('does not block repeated duplicate-ID findings', () => {
    expect(canInstallAfterCompatibilityReview([
      duplicateReportFinding,
      duplicateReportFinding,
      duplicatePreInstallFinding,
    ], false, true, false)).toBe(true);
  });

  it('allows potential and unknown findings together after a completed snapshot-backed review', () => {
    expect(canInstallAfterCompatibilityReview([
      { status: 'potential' },
      { status: 'unknown' },
      duplicateReportFinding,
    ], false, true, false)).toBe(true);
  });

  it('keeps unknown and duplicate findings non-blocking when combined', () => {
    expect(getInstallFindingPolicy(duplicatePreInstallFinding).presentationStatus).toBe('potential');
    expect(canInstallAfterCompatibilityReview([
      duplicatePreInstallFinding,
      { status: 'unknown', reason: 'metadata_incomplete' },
    ], false, true, false)).toBe(true);
  });

  it('uses the same duplicate-ID classification for presentation and install authorization', () => {
    expect(getPresentationStatus(duplicatePreInstallFinding)).toBe('potential');
    expect(getInstallFindingPolicy(duplicatePreInstallFinding).presentationStatus)
      .toBe(getPresentationStatus(duplicatePreInstallFinding));
    expect(canInstallAfterCompatibilityReview([duplicatePreInstallFinding], false, true, false)).toBe(true);
  });

  it('requires an explicit override for confirmed conflicts', () => {
    expect(canInstallAfterCompatibilityReview([{ status: 'confirmed' }], false, true, false)).toBe(false);
    expect(canInstallAfterCompatibilityReview([{ status: 'confirmed' }], false, true, true)).toBe(true);
  });

  it('does not install while analysis is busy or without a snapshot', () => {
    expect(canInstallAfterCompatibilityReview([], true, true, false)).toBe(false);
    expect(canInstallAfterCompatibilityReview([], false, false, false)).toBe(false);
    expect(canInstallAfterCompatibilityReview(null, false, false, false)).toBe(false);
  });
});

describe('getInstallReviewDecision', () => {
  it('reports a clear review only for a complete analysis without findings', () => {
    expect(getInstallReviewDecision([], false)).toMatchObject({ status: 'clear', requiresOverride: false });
    expect(getInstallReviewDecision([], true)).toMatchObject({ status: 'incomplete', requiresOverride: false });
  });

  it('reports unknown-only as incomplete and never as a conflict', () => {
    const decision = getInstallReviewDecision([
      { status: 'unknown', reason: 'metadata_incomplete' },
      { status: 'unknown', reason: 'environment_version_unknown' },
    ], true);
    expect(decision.status).toBe('incomplete');
    expect(decision.hasUnknown).toBe(true);
    expect(decision.requiresOverride).toBe(false);
    expect(canInstallAfterCompatibilityReview(
      [{ status: 'unknown', reason: 'metadata_incomplete' }], false, true, false,
    )).toBe(true);
  });

  it('treats a duplicate identifier as a potential risk that needs no override', () => {
    const findings = [
      { status: 'confirmed' as const, reason: 'duplicate_mod_id' },
      { status: 'unknown' as const, reason: 'metadata_incomplete' },
    ];
    const decision = getInstallReviewDecision(findings, true);

    expect(decision.status).toBe('potential');
    expect(decision.hasPotential).toBe(true);
    expect(decision.requiresOverride).toBe(false);
    expect(canInstallAfterCompatibilityReview(findings, false, true, false)).toBe(true);
  });

  it('requires an override exactly when the install gate blocks the batch', () => {
    const sets = [
      [] as const,
      [{ status: 'unknown' as const }],
      [{ status: 'potential' as const }],
      [duplicatePreInstallFinding],
      [confirmedPreInstallConflict],
      [duplicatePreInstallFinding, confirmedPreInstallConflict],
      [{ status: 'confirmed' as const, reason: 'loader_dependency_mismatch' }],
    ];
    for (const findings of sets) {
      const decision = getInstallReviewDecision(findings, false);
      expect(decision.requiresOverride).toBe(!canInstallAfterCompatibilityReview(findings, false, true, false));
      expect(canInstallAfterCompatibilityReview(findings, false, true, true)).toBe(true);
    }
  });
});

/**
 * Review inputs captured from the Rust analyzer through
 * `analyze_install_candidates` with real JAR descriptors. The component and the
 * install gate consume exactly `preInstallFindings`, so these fixtures keep the
 * backend contract and the user-facing classification in sync.
 */
describe('install review scenarios from the analyzer', () => {
  const mod = (name: string, role: PreInstallMod['role'], versions: string[]): PreInstallMod => ({ name, role, versions });

  // EMF + ETF: two unverifiable causes each (dependency range, Java version)
  // and a disabled installed mod that produced a report-only potential finding.
  const unknownOnly: PreInstallFinding[] = [
    {
      status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
      source: mod('[EMF] Entity Model Features', 'candidate', ['2.0.4']),
      related: [mod('Sodium', 'installed', ['0.9.2+mc26.3'])],
      participants: [], requirement: 'not-a-range',
    },
    {
      status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
      source: mod('[ETF] Entity Texture Features', 'dependency', ['6.0.3']),
      related: [mod('Sodium', 'installed', ['0.9.2+mc26.3'])],
      participants: [], requirement: 'not-a-range',
    },
    {
      status: 'unknown', kind: 'other', reason: 'environment_version_unknown',
      source: mod('[EMF] Entity Model Features', 'candidate', ['2.0.4']),
      related: [], participants: [], requirement: '>=21',
    },
    {
      status: 'unknown', kind: 'other', reason: 'environment_version_unknown',
      source: mod('[ETF] Entity Texture Features', 'dependency', ['6.0.3']),
      related: [], participants: [], requirement: '>=21',
    },
  ];

  // VeinMiner repeats an installed mod's internal ID and also has one
  // unverifiable dependency range.
  const duplicateAndUnknown: PreInstallFinding[] = [
    {
      status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
      source: mod('VeinMiner', 'candidate', ['2.0.0']),
      related: [mod('Sodium', 'installed', ['0.9.2+mc26.3'])],
      participants: [], requirement: 'not-a-range',
    },
    {
      status: 'confirmed', kind: 'duplicate', reason: 'duplicate_mod_id',
      source: null, related: [],
      participants: [
        mod('VeinMiner', 'candidate', ['2.0.0']),
        mod('Async', 'installed', ['0.1.0']),
      ],
      requirement: null,
    },
  ];

  const confirmedMismatch: PreInstallFinding[] = [{
    status: 'confirmed', kind: 'dependency', reason: 'dependency_version_mismatch',
    source: mod('Sodium Extra', 'candidate', ['0.5.10']),
    related: [mod('Sodium', 'installed', ['0.9.2+mc26.3'])],
    participants: [], requirement: '>=1.0',
  }];

  const confirmedAndUnknown: PreInstallFinding[] = [
    ...confirmedMismatch,
    {
      status: 'unknown', kind: 'dependency', reason: 'dependency_version_unverified',
      source: mod('[EMF] Entity Model Features', 'candidate', ['2.0.4']),
      related: [mod('Sodium', 'installed', ['0.9.2+mc26.3'])],
      participants: [], requirement: 'not-a-range',
    },
  ];

  it('treats an unknown-only batch as an incomplete review, never as a conflict', () => {
    // The analyzer marks the report incomplete whenever it has an unknown finding.
    const decision = getInstallReviewDecision(unknownOnly, true);

    expect(decision.status).toBe('incomplete');
    expect(decision.hasUnknown).toBe(true);
    expect(decision.hasPotential).toBe(false);
    expect(decision.requiresOverride).toBe(false);
    expect(canInstallAfterCompatibilityReview(unknownOnly, false, true, false)).toBe(true);
  });

  it('lowers duplicate-ID risk to potential and keeps the batch installable', () => {
    expect(getInstallFindingPolicy(duplicateAndUnknown[1])).toEqual({
      presentationStatus: 'potential',
      requiresOverride: false,
    });

    const decision = getInstallReviewDecision(duplicateAndUnknown, true);
    expect(decision.status).toBe('potential');
    expect(decision.hasPotential).toBe(true);
    expect(decision.hasUnknown).toBe(true);
    expect(decision.requiresOverride).toBe(false);
    expect(canInstallAfterCompatibilityReview(duplicateAndUnknown, false, true, false)).toBe(true);
  });

  it('blocks a confirmed dependency mismatch until the override is checked', () => {
    const decision = getInstallReviewDecision(confirmedMismatch, false);

    expect(decision.status).toBe('confirmed');
    expect(decision.requiresOverride).toBe(true);
    expect(canInstallAfterCompatibilityReview(confirmedMismatch, false, true, false)).toBe(false);
    expect(canInstallAfterCompatibilityReview(confirmedMismatch, false, true, true)).toBe(true);
  });

  it('keeps a confirmed conflict blocking while unknown information stays informational', () => {
    const decision = getInstallReviewDecision(confirmedAndUnknown, true);

    expect(decision.status).toBe('confirmed');
    expect(decision.hasUnknown).toBe(true);
    expect(decision.requiresOverride).toBe(true);
    expect(canInstallAfterCompatibilityReview(confirmedAndUnknown, false, true, false)).toBe(false);
    expect(canInstallAfterCompatibilityReview(confirmedAndUnknown, false, true, true)).toBe(true);
  });

  it('still requires a review and a snapshot for every scenario', () => {
    for (const findings of [unknownOnly, duplicateAndUnknown, confirmedMismatch, confirmedAndUnknown]) {
      expect(canInstallAfterCompatibilityReview(findings, true, true, true)).toBe(false);
      expect(canInstallAfterCompatibilityReview(findings, false, false, true)).toBe(false);
      expect(canInstallAfterCompatibilityReview(null, false, true, true)).toBe(false);
    }
  });
});
