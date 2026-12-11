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

export interface FreeTypeAdvisory {
  id: string;
  affected_versions: string;
  fixed_version: string;
  url: string;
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
    ...report.advisories.map((advisory) => advisory.url),
    ...(report.source_url ? [report.source_url] : []),
  ].filter(Boolean))];
}
