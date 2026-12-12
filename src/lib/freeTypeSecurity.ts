import type { MessageKey } from './i18n/en';

export type FreeTypeStatus =
  | 'vulnerable'
  | 'no_known_advisory'
  | 'unknown'
  | 'not_used';

export type FreeTypeIntegrity =
  | 'verified'
  | 'not_installed'
  | 'mismatch'
  | 'error'
  | 'not_applicable';

export type FreeTypeAdvisorySeverity = 'high' | 'medium';
export type FreeTypeAdvisoryConfidence = 'confirmed';

export interface FreeTypeAdvisory {
  id: string;
  library: string;
  affected_versions: string;
  fixed_version: string;
  severity: FreeTypeAdvisorySeverity;
  confidence: FreeTypeAdvisoryConfidence;
  sources: string[];
}

export interface FreeTypeReport {
  status: FreeTypeStatus;
  freetype_version: string | null;
  lwjgl_version: string | null;
  library_name: string | null;
  integrity: FreeTypeIntegrity;
  integrity_detail: string | null;
  advisories: FreeTypeAdvisory[];
  recommendation: 'update_minecraft_or_avoid_server_packs' | 'none';
  mapping_source: string | null;
  source_url: string | null;
  reason: string | null;
}

export type FreeTypeNoticeKind = 'vulnerability' | 'integrity';

/**
 * The main instance view only shows actionable security findings.
 *
 * A confirmed advisory always wins. A local file hash mismatch is also a real
 * security finding and must not be hidden together with the noisy "unknown
 * version" diagnostics. An unlisted or unknown FreeType version is not shown:
 * it is not evidence of a vulnerability and is not evidence of safety either.
 */
export function freeTypeNoticeKind(report: FreeTypeReport): FreeTypeNoticeKind | null {
  if (report.status === 'vulnerable') return 'vulnerability';
  if (report.integrity === 'mismatch') return 'integrity';
  return null;
}

export function advisoryDescriptionKey(id: string): MessageKey {
  return `instance_security.${id.toLowerCase().replace(/-/g, '_')}` as MessageKey;
}

export function advisoryImpactKey(id: string): MessageKey {
  return `instance_security.freetype_impact_${id.toLowerCase().replace(/-/g, '_')}` as MessageKey;
}

export function advisoryConditionsKey(id: string): MessageKey {
  return `instance_security.freetype_condition_${id.toLowerCase().replace(/-/g, '_')}` as MessageKey;
}

/** Localized label for a diagnostic source URL. Brand names stay as-is. */
export function advisorySourceLabel(url: string): string {
  try {
    const parsed = new URL(url);
    const host = parsed.hostname.replace(/^www\./, '').toLowerCase();
    if (host === 'nvd.nist.gov') return 'NVD';
    if (host === 'github.com') {
      if (parsed.pathname.startsWith('/advisories/')) return 'GitHub Advisory';
      if (parsed.pathname.toLowerCase().includes('lwjgl')) return 'LWJGL release';
      return 'GitHub';
    }
    if (host === 'cisa.gov') return 'CISA KEV';
    if (host === 'openwall.com') return 'oss-security';
    if (host === 'facebook.com') return 'Meta advisory';
    if (host === 'gitlab.com' || host === 'gitlab.freedesktop.org') return 'FreeType commit';
    if (host === 'lwjgl.org') return 'LWJGL';
    return host;
  } catch {
    return url;
  }
}

export function advisorySeverityKey(severity: FreeTypeAdvisorySeverity): MessageKey {
  return `instance_security.severity_${severity}` as MessageKey;
}

export function advisoryConfidenceKey(confidence: FreeTypeAdvisoryConfidence): MessageKey {
  return `instance_security.confidence_${confidence}` as MessageKey;
}

export function mappingSourceKey(source: string | null): MessageKey {
  return source === 'mojang_artifact'
    ? 'instance_security.mapping_mojang'
    : 'instance_security.mapping_lwjgl';
}

export function integrityStatusKey(integrity: FreeTypeIntegrity): MessageKey {
  return `instance_security.integrity_status_${integrity}` as MessageKey;
}

const LOCALIZED_AFFECTED_VERSIONS = new Set([
  'CVE-2025-27363',
  'CVE-2026-23865',
]);

/**
 * Localized affected-version text for the advisories built into this UI.
 *
 * The backend string stays available for diagnostics and for newer advisories
 * this frontend does not know yet. Known CVEs must not show an English range
 * ("and earlier") inside the Russian interface.
 */
export function advisoryAffectedVersionsKey(id: string): MessageKey | null {
  if (!LOCALIZED_AFFECTED_VERSIONS.has(id)) return null;
  return `instance_security.freetype_affected_${id.toLowerCase().replace(/-/g, '_')}` as MessageKey;
}

/** Latest fixed release among all advisories affecting this version. */
export function latestFixedVersion(report: FreeTypeReport): string | null {
  const versions = report.advisories
    .map((advisory) => advisory.fixed_version)
    .filter(Boolean)
    .sort((left, right) =>
      left.localeCompare(right, undefined, { numeric: true, sensitivity: 'base' }),
    );
  return versions.length > 0 ? versions[versions.length - 1] : null;
}

/** Deduplicated official advisory URLs, preserving the backend order. */
export function advisoryUrls(report: FreeTypeReport): string[] {
  return [...new Set([
    ...report.advisories.flatMap((advisory) => advisory.sources),
    ...(report.source_url ? [report.source_url] : []),
  ].filter(Boolean))];
}
