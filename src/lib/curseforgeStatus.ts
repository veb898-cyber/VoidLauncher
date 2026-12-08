/**
 * Renderer-side mirror of the backend CurseForge kill switch.
 *
 * The backend (`src-tauri/src/curseforge.rs`) is authoritative and fails
 * closed: while its flag is `false`, no CurseForge API request can leave the
 * process. This renderer flag only prevents the UI from starting requests that
 * would immediately fail, and drives the neutral "temporarily unavailable"
 * state. Change both flags together after official API access and an approved
 * usage architecture are confirmed.
 */
export const CURSEFORGE_INTEGRATION_ENABLED = false;

/**
 * Exact English reason returned by the backend. Kept in sync with
 * `curseforge::UNAVAILABLE_MESSAGE`; the UI maps it to a localized message.
 */
export const CURSEFORGE_UNAVAILABLE_MESSAGE =
  'CurseForge integration is temporarily unavailable while official API access is being arranged.';

/** i18n key of the localized neutral CurseForge message. */
export const CURSEFORGE_UNAVAILABLE_KEY = 'modpacks.curseforge_unavailable';

/**
 * True when an error means "CurseForge is temporarily disabled" rather than a
 * real failure. Accepts both the backend message and a stable error code.
 */
export function isCurseforgeUnavailable(error: unknown): boolean {
  const text = String(error ?? '');
  return (
    text.includes(CURSEFORGE_UNAVAILABLE_MESSAGE)
    || /CurseForge integration is temporarily unavailable/i.test(text)
    || /curseforge_unavailable/i.test(text)
  );
}
