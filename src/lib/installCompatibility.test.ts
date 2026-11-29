import { describe, expect, it } from 'vitest';
import { canInstallAfterCompatibilityReview } from './installCompatibility';

describe('canInstallAfterCompatibilityReview', () => {
  it('allows potential and unknown findings after a snapshot-backed review', () => {
    expect(canInstallAfterCompatibilityReview(
      [{ status: 'potential' }, { status: 'unknown' }], false, true, false,
    )).toBe(true);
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
