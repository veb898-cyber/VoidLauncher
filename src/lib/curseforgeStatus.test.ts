import { describe, expect, it } from 'vitest';
import {
  CURSEFORGE_INTEGRATION_ENABLED,
  CURSEFORGE_UNAVAILABLE_MESSAGE,
  isCurseforgeUnavailable,
} from './curseforgeStatus';

describe('CurseForge kill switch', () => {
  it('is disabled in this build', () => {
    expect(CURSEFORGE_INTEGRATION_ENABLED).toBe(false);
  });

  it('recognizes the neutral backend error and the stable code', () => {
    expect(isCurseforgeUnavailable(CURSEFORGE_UNAVAILABLE_MESSAGE)).toBe(true);
    expect(isCurseforgeUnavailable(new Error(CURSEFORGE_UNAVAILABLE_MESSAGE))).toBe(true);
    expect(isCurseforgeUnavailable('curseforge_unavailable')).toBe(true);
  });

  it('does not hide unrelated failures behind the CurseForge message', () => {
    expect(isCurseforgeUnavailable('network down')).toBe(false);
    expect(isCurseforgeUnavailable(new Error('checksum mismatch'))).toBe(false);
    expect(isCurseforgeUnavailable(null)).toBe(false);
    expect(isCurseforgeUnavailable(undefined)).toBe(false);
  });
});
