// @ts-expect-error Node types are not part of the frontend TypeScript setup.
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import {
  advisoryAffectedVersionsKey,
  advisoryConditionsKey,
  advisoryConfidenceKey,
  advisoryDescriptionKey,
  advisoryImpactKey,
  advisorySeverityKey,
  advisorySourceLabel,
  advisoryUrls,
  freeTypeNoticeKind,
  integrityStatusKey,
  latestFixedVersion,
  mappingSourceKey,
  type FreeTypeReport,
} from './freeTypeSecurity';

function report(overrides: Partial<FreeTypeReport> = {}): FreeTypeReport {
  return {
    status: 'no_known_advisory',
    freetype_version: '2.15.0',
    lwjgl_version: '3.3.6',
    library_name: 'org.lwjgl:lwjgl-freetype:3.3.6',
    integrity: 'verified',
    integrity_detail: null,
    advisories: [],
    recommendation: 'none',
    mapping_source: 'lwjgl_release_notes',
    source_url: null,
    reason: null,
    ...overrides,
  };
}

const advisory = {
  id: 'CVE-2025-27363',
  library: 'FreeType',
  affected_versions: '2.13.0 and earlier',
  fixed_version: '2.13.1',
  severity: 'high' as const,
  confidence: 'confirmed' as const,
  sources: [
    'https://www.facebook.com/security/advisories/cve-2025-27363',
    'https://nvd.nist.gov/vuln/detail/CVE-2025-27363',
  ],
};

describe('FreeType user-facing notice policy', () => {
  it('shows a compact warning only for a confirmed vulnerable version', () => {
    expect(
      freeTypeNoticeKind(report({
        status: 'vulnerable',
        advisories: [advisory],
      })),
    ).toBe('vulnerability');
  });

  it('hides an unlisted version instead of calling it unsafe', () => {
    expect(freeTypeNoticeKind(report())).toBeNull();
  });

  it('hides unknown and not-used checks', () => {
    expect(freeTypeNoticeKind(report({ status: 'unknown' }))).toBeNull();
    expect(freeTypeNoticeKind(report({ status: 'not_used' }))).toBeNull();
  });

  it('does not show a "safe" notice for a known unaffected version', () => {
    expect(
      freeTypeNoticeKind(report({
        status: 'no_known_advisory',
        freetype_version: '2.15.0',
        integrity: 'verified',
      })),
    ).toBeNull();
  });

  it('still surfaces a real local integrity mismatch', () => {
    expect(
      freeTypeNoticeKind(report({
        status: 'no_known_advisory',
        integrity: 'mismatch',
      })),
    ).toBe('integrity');
  });

  it('does not surface an unreadable local hash as a vulnerability warning', () => {
    expect(
      freeTypeNoticeKind(report({
        status: 'no_known_advisory',
        integrity: 'error',
      })),
    ).toBeNull();
  });
});

describe('FreeType advisory details', () => {
  it('maps CVEs to localized copy', () => {
    expect(advisoryDescriptionKey('CVE-2025-27363')).toBe(
      'instance_security.cve_2025_27363',
    );
    expect(advisoryImpactKey('CVE-2026-23865')).toBe(
      'instance_security.freetype_impact_cve_2026_23865',
    );
    expect(advisoryConditionsKey('CVE-2026-23865')).toBe(
      'instance_security.freetype_condition_cve_2026_23865',
    );
    expect(advisorySeverityKey('high')).toBe('instance_security.severity_high');
    expect(advisoryConfidenceKey('confirmed')).toBe(
      'instance_security.confidence_confirmed',
    );
    expect(mappingSourceKey('mojang_artifact')).toBe(
      'instance_security.mapping_mojang',
    );
    expect(mappingSourceKey('lwjgl_release_notes')).toBe(
      'instance_security.mapping_lwjgl',
    );
    expect(integrityStatusKey('mismatch')).toBe(
      'instance_security.integrity_status_mismatch',
    );
    expect(integrityStatusKey('verified')).toBe(
      'instance_security.integrity_status_verified',
    );
  });

  it('maps built-in advisories to localized affected-version text', () => {
    expect(advisoryAffectedVersionsKey('CVE-2025-27363')).toBe(
      'instance_security.freetype_affected_cve_2025_27363',
    );
    expect(advisoryAffectedVersionsKey('CVE-2026-23865')).toBe(
      'instance_security.freetype_affected_cve_2026_23865',
    );
  });

  it('falls back to the backend range for an advisory this UI does not know', () => {
    expect(advisoryAffectedVersionsKey('CVE-2099-0001')).toBeNull();
  });

  it('uses numeric ordering when several fixes are present', () => {
    expect(
      latestFixedVersion(report({
        advisories: [
          { ...advisory, fixed_version: '2.14.2' },
          { ...advisory, id: 'CVE-2026-23865', fixed_version: '2.13.1' },
        ],
      })),
    ).toBe('2.14.2');
  });

  it('deduplicates official advisory URLs and preserves source order', () => {
    expect(
      advisoryUrls(report({
        advisories: [advisory, { ...advisory }],
        source_url: advisory.sources[1],
      })),
    ).toEqual(advisory.sources);
  });

  it('keeps the compact notice theme-aware in normal themes and Liquid Glass', () => {
    const css = readFileSync(new URL('../index.css', import.meta.url), 'utf8');
    expect(css).toContain('.instance-security-notice');
    expect(css).toContain('border-left: 3px solid var(--color-warning)');
    expect(css).toContain("[data-theme='lg'] .instance-security-notice");
    expect(css).toContain('background: var(--lg-well)');
  });

  it('labels diagnostic links without exposing raw hosts', () => {
    expect(advisorySourceLabel('https://nvd.nist.gov/vuln/detail/CVE-2025-27363')).toBe('NVD');
    expect(advisorySourceLabel('https://github.com/advisories/GHSA-878v-mxg6-vj8f')).toBe('GitHub Advisory');
    expect(advisorySourceLabel('https://github.com/LWJGL/lwjgl3/releases/tag/3.3.3')).toBe('LWJGL release');
    expect(advisorySourceLabel('https://gitlab.com/freetype/freetype/-/commit/abc')).toBe('FreeType commit');
  });
});
