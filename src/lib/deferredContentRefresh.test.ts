import { describe, expect, it } from 'vitest';
import { DeferredContentRefresh } from './deferredContentRefresh';

describe('DeferredContentRefresh', () => {
  it('coalesces watcher changes until ContentManager can reload', () => {
    const refresh = new DeferredContentRefresh();

    refresh.defer();
    refresh.defer();
    expect(refresh.consume(true)).toBe(false);
    expect(refresh.consume(false)).toBe(true);
    expect(refresh.consume(false)).toBe(false);
  });

  it('clears a pending refresh when a direct reload already handled it', () => {
    const refresh = new DeferredContentRefresh();
    refresh.defer();

    refresh.clear();

    expect(refresh.consume(false)).toBe(false);
  });
});
