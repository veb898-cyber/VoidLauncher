import { describe, expect, it } from 'vitest';
import { canInstallAfterCompatibilityReview } from './installCompatibility';
import { getInstallFindingPolicy } from './installCompatibilityPolicy';
import { getPresentationStatus } from './installCompatibilityPresentation';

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
