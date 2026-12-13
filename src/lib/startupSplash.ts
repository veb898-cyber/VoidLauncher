export const MIN_SPLASH_INTRO_MS = 520;
export const REDUCED_SPLASH_INTRO_MS = 80;
export const SPLASH_INIT_TIMEOUT_MS = 6000;
export const SPLASH_EXIT_DURATION_MS = 280;

export interface CoordinateSplashOptions {
  splashElement: HTMLElement | null;
  readinessPromise: Promise<unknown>;
  startedAtMs?: number;
  now?: () => number;
  reducedMotion?: boolean;
  minIntroMs?: number;
  timeoutMs?: number;
  exitMs?: number;
  onBeforeHide?: () => void;
  onDone?: () => void;
}

export function prefersReducedSplashMotion(): boolean {
  if (typeof document !== 'undefined' && document.documentElement.dataset.reduceEffects === 'on') {
    return true;
  }
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  }
  return false;
}

/**
 * Coordinates the initial splash transition around both:
 * 1. A short minimum brand reveal (~520 ms intro + ~280 ms exit, or ~80 ms
 *    intro when reduced motion is active) so fast machines never flash-cut.
 * 2. Real app readiness (initial Home chunk + config/auth/accounts hydration),
 *    holding calmly in `is-waiting` mode on slower starts without faking
 *    progress percentages, and always releasing cleanly on error or timeout.
 */
export function coordinateStartupSplash(options: CoordinateSplashOptions): () => void {
  const {
    splashElement,
    readinessPromise,
    now = () => (typeof performance !== 'undefined' ? performance.now() : Date.now()),
    reducedMotion = prefersReducedSplashMotion(),
    minIntroMs = reducedMotion ? REDUCED_SPLASH_INTRO_MS : MIN_SPLASH_INTRO_MS,
    timeoutMs = SPLASH_INIT_TIMEOUT_MS,
    exitMs = SPLASH_EXIT_DURATION_MS,
    onBeforeHide,
    onDone,
  } = options;

  const globalStart =
    typeof window !== 'undefined'
      ? (window as unknown as { __voidSplashStart?: number; __voidSplashFailsafe?: number }).__voidSplashStart
      : undefined;
  const startedAtMs = options.startedAtMs ?? (typeof globalStart === 'number' ? globalStart : now());

  let disposed = false;
  let readyOrTimedOut = false;
  let exitStarted = false;
  let finished = false;
  let waitTimer: ReturnType<typeof setTimeout> | undefined;
  let introTimer: ReturnType<typeof setTimeout> | undefined;
  let timeoutTimer: ReturnType<typeof setTimeout> | undefined;
  let removeTimer: ReturnType<typeof setTimeout> | undefined;

  const clearInlineFailsafe = () => {
    if (typeof window === 'undefined') return;
    const w = window as unknown as { __voidSplashFailsafe?: ReturnType<typeof setTimeout> };
    if (w.__voidSplashFailsafe !== undefined) {
      clearTimeout(w.__voidSplashFailsafe);
      w.__voidSplashFailsafe = undefined;
    }
  };

  const cleanupTimers = () => {
    if (waitTimer !== undefined) clearTimeout(waitTimer);
    if (introTimer !== undefined) clearTimeout(introTimer);
    if (timeoutTimer !== undefined) clearTimeout(timeoutTimer);
    if (removeTimer !== undefined) clearTimeout(removeTimer);
    waitTimer = undefined;
    introTimer = undefined;
    timeoutTimer = undefined;
    removeTimer = undefined;
  };

  const complete = () => {
    if (finished) return;
    finished = true;
    cleanupTimers();
    clearInlineFailsafe();
    splashElement?.remove();
    onDone?.();
  };

  const startExit = () => {
    if (disposed || exitStarted) return;
    exitStarted = true;
    cleanupTimers();
    clearInlineFailsafe();
    onBeforeHide?.();
    if (!splashElement) {
      complete();
      return;
    }
    splashElement.classList.remove('is-waiting');
    splashElement.classList.add('is-leaving');
    splashElement.setAttribute('aria-hidden', 'true');
    const handleTransitionEnd = (e: Event) => {
      if (e.target === splashElement) {
        splashElement.removeEventListener('transitionend', handleTransitionEnd);
        complete();
      }
    };
    splashElement.addEventListener?.('transitionend', handleTransitionEnd);
    removeTimer = setTimeout(() => {
      splashElement.removeEventListener?.('transitionend', handleTransitionEnd);
      complete();
    }, exitMs);
  };

  if (!splashElement) {
    complete();
    return () => {
      disposed = true;
      cleanupTimers();
    };
  }

  const triggerExitWhenIntroComplete = () => {
    if (disposed || exitStarted) return;
    const elapsed = Math.max(0, now() - startedAtMs);
    const remaining = Math.max(0, minIntroMs - elapsed);
    if (remaining === 0) {
      startExit();
    } else {
      introTimer = setTimeout(() => {
        introTimer = undefined;
        startExit();
      }, remaining);
    }
  };

  // Switch into calm waiting motion once the opening emblem choreography completes
  // if app initialization is still underway.
  const initialElapsed = Math.max(0, now() - startedAtMs);
  const untilWait = Math.max(0, minIntroMs - initialElapsed);
  if (!reducedMotion) {
    waitTimer = setTimeout(() => {
      waitTimer = undefined;
      if (!disposed && !readyOrTimedOut && !exitStarted) {
        splashElement.classList.add('is-waiting');
      }
    }, untilWait);
  }

  timeoutTimer = setTimeout(() => {
    timeoutTimer = undefined;
    if (!disposed && !readyOrTimedOut) {
      readyOrTimedOut = true;
      triggerExitWhenIntroComplete();
    }
  }, timeoutMs);

  Promise.resolve(readinessPromise).then(
    () => {
      if (disposed || readyOrTimedOut) return;
      readyOrTimedOut = true;
      triggerExitWhenIntroComplete();
    },
    () => {
      if (disposed || readyOrTimedOut) return;
      readyOrTimedOut = true;
      triggerExitWhenIntroComplete();
    },
  );

  return () => {
    disposed = true;
    cleanupTimers();
  };
}
