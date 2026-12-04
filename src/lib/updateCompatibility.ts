import type { UpdateInfo } from '../stores/updateCheckStore';
import {
  canInstallAfterCompatibilityReview,
  type InstallFindingLike,
} from './installCompatibility';

/**
 * Update-specific glue around the pre-install compatibility review.
 *
 * An update is analyzed as a replacement: the candidate is the new version and
 * the currently installed file of the same project is removed from the
 * installed set the analyzer compares against. Everything here is pure so the
 * signature, the replaced set and the install gate stay testable.
 */

export interface UpdateReviewCandidate {
  project_id: string;
  version_id: string;
  name: string;
  version_label: string;
  icon_url: null;
  file: {
    url: string;
    filename: string;
    sha1: string | null;
    file_id: string | null;
  };
  depth: number;
  required_by: string[];
  is_root: boolean;
  provider: string;
}

function normalizedProvider(update: UpdateInfo): 'modrinth' | 'curseforge' {
  return update.provider === 'curseforge' ? 'curseforge' : 'modrinth';
}

/** Payload for `cmd_analyze_install_compatibility` (one root per update). */
export function updateReviewCandidates(updates: readonly UpdateInfo[]): UpdateReviewCandidate[] {
  return updates.map((update) => ({
    project_id: update.projectId,
    version_id: update.versionId,
    name: update.name,
    version_label: update.newVersion,
    icon_url: null,
    file: {
      url: update.downloadUrl,
      filename: update.filename,
      sha1: update.expectedSha1 || null,
      file_id: update.fileId ?? null,
    },
    depth: 0,
    required_by: [],
    is_root: true,
    provider: normalizedProvider(update),
  }));
}

/** Old installed files the reviewed batch replaces. */
export function updateReplacedFilenames(updates: readonly UpdateInfo[]): string[] {
  return [...new Set(updates.map((update) => update.oldFilename))];
}

/**
 * Identity of one reviewed update batch. Changing the target version, file,
 * checksum, old file or the batch composition invalidates an earlier review.
 */
export function updateSelectionSignature(updates: readonly UpdateInfo[]): string {
  return JSON.stringify(
    updates
      .map((update) => [
        'update',
        normalizedProvider(update),
        update.projectId,
        update.oldVersion,
        update.oldFilename,
        update.versionId,
        update.fileId ?? '',
        update.expectedSha1,
        update.filename,
        update.newVersion,
      ])
      .sort(),
  );
}

export interface UpdateReviewRequest {
  candidates: UpdateReviewCandidate[];
  replacedFilenames: string[];
  signature: string;
}

export type UpdateReviewNoticeKind = 'snapshotChanged' | 'staleReview';

export interface UpdateReviewNotice {
  messageKey:
    | 'manager.update_review_snapshot_changed'
    | 'manager.update_review_stale';
  /**
   * A stopped batch is an error, not a cosmetic warning: users who hide
   * warnings (the default) must still learn that nothing else was installed.
   * A stale review is informational and `info` is always shown.
   */
  severity: 'error' | 'info';
}

export function updateReviewNotice(kind: UpdateReviewNoticeKind): UpdateReviewNotice {
  return kind === 'snapshotChanged'
    ? { messageKey: 'manager.update_review_snapshot_changed', severity: 'error' }
    : { messageKey: 'manager.update_review_stale', severity: 'info' };
}

/**
 * One analyzer request for the whole reviewed batch. Selecting several
 * updates must never turn into independent per-mod reviews.
 */
export function buildUpdateReviewRequest(updates: readonly UpdateInfo[]): UpdateReviewRequest {
  return {
    candidates: updateReviewCandidates(updates),
    replacedFilenames: updateReplacedFilenames(updates),
    signature: updateSelectionSignature(updates),
  };
}

export interface ReviewedUpdateGate {
  reviewedSignature: string;
  currentUpdates: readonly UpdateInfo[];
  findings: readonly InstallFindingLike[] | null;
  busy: boolean;
  hasSnapshot: boolean;
  allowConfirmed: boolean;
}

/**
 * The update may be published only when the review still belongs to the
 * current update set and the shared compatibility policy authorizes it.
 */
export function canApplyReviewedUpdates(input: ReviewedUpdateGate): boolean {
  if (input.busy) return false;
  if (input.reviewedSignature !== updateSelectionSignature(input.currentUpdates)) return false;
  return canInstallAfterCompatibilityReview(
    input.findings,
    input.busy,
    input.hasSnapshot,
    input.allowConfirmed,
  );
}
