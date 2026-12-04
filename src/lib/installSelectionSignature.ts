/**
 * Identity of the exact install set a compatibility review belongs to.
 *
 * The snapshot fingerprint only proves that the installed `mods` folder did not
 * change. It cannot tell whether the user swapped a version, replaced a file,
 * or let the resolver pick a different dependency set after the review was
 * produced. Every field below feeds `cmd_analyze_install_compatibility`, so a
 * change to any of them must invalidate the previous review.
 */
export interface SelectionSignatureItem {
  filename: string;
  source?: string;
  projectId: string;
  versionId?: string;
  fileId?: string;
  sha1?: string;
  isDependency?: boolean;
}

export function selectionSignatureOf(items: readonly SelectionSignatureItem[]): string {
  return JSON.stringify(
    items.map((item) => [
      item.source || 'modrinth',
      item.projectId,
      item.versionId ?? '',
      item.fileId ?? '',
      item.sha1 ?? '',
      item.filename,
      item.isDependency === true,
    ]),
  );
}
