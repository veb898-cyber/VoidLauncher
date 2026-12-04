/** Coalesce content watcher events while ContentManager cannot reload. */
export class DeferredContentRefresh {
  private pending = false;

  defer(): void {
    this.pending = true;
  }

  consume(isBlocked: boolean): boolean {
    if (isBlocked) return false;
    const pending = this.pending;
    this.pending = false;
    return pending;
  }

  clear(): void {
    this.pending = false;
  }
}
