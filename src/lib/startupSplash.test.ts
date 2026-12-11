import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  MIN_SPLASH_INTRO_MS,
  REDUCED_SPLASH_INTRO_MS,
  SPLASH_EXIT_DURATION_MS,
  SPLASH_INIT_TIMEOUT_MS,
  coordinateStartupSplash,
} from './startupSplash';

function createFakeSplash() {
  const classes = new Set<string>();
  const attrs = new Map<string, string>();
  const listeners = new Map<string, Set<(e: Event) => void>>();
  let removed = false;
  const el = {
    classList: {
      add: (c: string) => { classes.add(c); },
      remove: (c: string) => { classes.delete(c); },
      contains: (c: string) => classes.has(c),
    },
    setAttribute: (k: string, v: string) => { attrs.set(k, v); },
    getAttribute: (k: string) => attrs.get(k) ?? null,
    addEventListener: (type: string, fn: (e: Event) => void) => {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type)!.add(fn);
    },
    removeEventListener: (type: string, fn: (e: Event) => void) => {
      listeners.get(type)?.delete(fn);
    },
    remove: () => { removed = true; },
  };
  return {
    el: el as unknown as HTMLElement,
    hasClass: (c: string) => classes.has(c),
    isRemoved: () => removed,
    getAttr: (k: string) => attrs.get(k) ?? null,
  };
}

describe('coordinateStartupSplash', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it('holds until MIN_SPLASH_INTRO_MS on fast readiness without entering waiting state, then exits cleanly', async () => {
    const splash = createFakeSplash();
    let nowMs = 0;
    let resolveReady!: () => void;
    const ready = new Promise<void>((res) => { resolveReady = res; });
    const onDone = vi.fn();

    coordinateStartupSplash({
      splashElement: splash.el,
      readinessPromise: ready,
      startedAtMs: 0,
      now: () => nowMs,
      reducedMotion: false,
      onDone,
    });

    nowMs = 40;
    await vi.advanceTimersByTimeAsync(40);
    resolveReady();
    await Promise.resolve();

    expect(splash.hasClass('is-leaving')).toBe(false);
    expect(splash.hasClass('is-waiting')).toBe(false);

    const remaining = MIN_SPLASH_INTRO_MS - nowMs;
    nowMs = MIN_SPLASH_INTRO_MS;
    await vi.advanceTimersByTimeAsync(remaining);

    expect(splash.hasClass('is-leaving')).toBe(true);
    expect(splash.getAttr('aria-hidden')).toBe('true');
    expect(splash.isRemoved()).toBe(false);

    await vi.advanceTimersByTimeAsync(SPLASH_EXIT_DURATION_MS);
    expect(splash.isRemoved()).toBe(true);
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it('switches into calm is-waiting phase during slow init and exits immediately once ready', async () => {
    const splash = createFakeSplash();
    let nowMs = 0;
    let resolveReady!: () => void;
    const ready = new Promise<void>((res) => { resolveReady = res; });
    const onDone = vi.fn();

    coordinateStartupSplash({
      splashElement: splash.el,
      readinessPromise: ready,
      startedAtMs: 0,
      now: () => nowMs,
      reducedMotion: false,
      onDone,
    });

    nowMs = MIN_SPLASH_INTRO_MS;
    await vi.advanceTimersByTimeAsync(MIN_SPLASH_INTRO_MS);
    expect(splash.hasClass('is-waiting')).toBe(true);
    expect(splash.hasClass('is-leaving')).toBe(false);

    nowMs = 1500;
    await vi.advanceTimersByTimeAsync(1500 - MIN_SPLASH_INTRO_MS);
    resolveReady();
    await Promise.resolve();
    await vi.advanceTimersByTimeAsync(0);

    expect(splash.hasClass('is-waiting')).toBe(false);
    expect(splash.hasClass('is-leaving')).toBe(true);

    await vi.advanceTimersByTimeAsync(SPLASH_EXIT_DURATION_MS);
    expect(splash.isRemoved()).toBe(true);
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it('never traps the splash when readiness rejects or stalls past timeout', async () => {
    const splashReject = createFakeSplash();
    let nowMs = 0;
    const rejected = Promise.reject(new Error('network down'));
    const done1 = vi.fn();

    coordinateStartupSplash({
      splashElement: splashReject.el,
      readinessPromise: rejected,
      startedAtMs: 0,
      now: () => nowMs,
      reducedMotion: false,
      onDone: done1,
    });

    nowMs = MIN_SPLASH_INTRO_MS;
    await vi.advanceTimersByTimeAsync(MIN_SPLASH_INTRO_MS);
    expect(splashReject.hasClass('is-leaving')).toBe(true);
    await vi.advanceTimersByTimeAsync(SPLASH_EXIT_DURATION_MS);
    expect(splashReject.isRemoved()).toBe(true);
    expect(done1).toHaveBeenCalledTimes(1);

    const splashStall = createFakeSplash();
    const never = new Promise<void>(() => {});
    const done2 = vi.fn();
    let nowStall = 0;
    coordinateStartupSplash({
      splashElement: splashStall.el,
      readinessPromise: never,
      startedAtMs: 0,
      now: () => nowStall,
      reducedMotion: false,
      onDone: done2,
    });
    nowStall = SPLASH_INIT_TIMEOUT_MS;
    await vi.advanceTimersByTimeAsync(SPLASH_INIT_TIMEOUT_MS);
    expect(splashStall.hasClass('is-leaving')).toBe(true);
    await vi.advanceTimersByTimeAsync(SPLASH_EXIT_DURATION_MS);
    expect(splashStall.isRemoved()).toBe(true);
    expect(done2).toHaveBeenCalledTimes(1);
  });

  it('uses shortened intro without waiting pulse under reduced motion', async () => {
    const splash = createFakeSplash();
    let nowMs = 0;
    const onDone = vi.fn();

    coordinateStartupSplash({
      splashElement: splash.el,
      readinessPromise: Promise.resolve(),
      startedAtMs: 0,
      now: () => nowMs,
      reducedMotion: true,
      onDone,
    });

    nowMs = REDUCED_SPLASH_INTRO_MS;
    await vi.advanceTimersByTimeAsync(REDUCED_SPLASH_INTRO_MS);
    expect(splash.hasClass('is-waiting')).toBe(false);
    expect(splash.hasClass('is-leaving')).toBe(true);
    await vi.advanceTimersByTimeAsync(SPLASH_EXIT_DURATION_MS);
    expect(splash.isRemoved()).toBe(true);
    expect(onDone).toHaveBeenCalledTimes(1);
  });
});
