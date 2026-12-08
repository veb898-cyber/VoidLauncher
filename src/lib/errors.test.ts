import { describe, expect, it } from 'vitest';
import { friendlyErrorMessage } from './errors';
import type { MessageKey } from './i18n';

const t = (key: MessageKey) => `t:${key}`;

describe('friendlyErrorMessage', () => {
  it('maps network failures', () => {
    expect(friendlyErrorMessage(new Error('connection reset by peer'), t)).toBe(
      't:errors.network',
    );
    expect(friendlyErrorMessage('request timed out', t)).toBe('t:errors.network');
  });

  it('keeps Ely.by integration guidance ahead of generic network mapping', () => {
    expect(
      friendlyErrorMessage(
        new Error(
          'Ely.by Skin Integration could not be prepared: Cannot reach Ely.by: connection reset',
        ),
        t,
      ),
    ).toBe('t:errors.elyby_skins');
  });

  it('maps the missing active account before generic launch errors', () => {
    expect(
      friendlyErrorMessage(
        'No active account is selected. Open Accounts, add an account if needed, and choose Make active.',
        t,
      ),
    ).toBe('t:errors.no_active_account');
    expect(friendlyErrorMessage('No account available to launch the game.', t)).toBe(
      't:errors.no_active_account',
    );
  });

  it('maps the disabled CurseForge integration to the neutral catalog message', () => {
    expect(
      friendlyErrorMessage(
        'CurseForge integration is temporarily unavailable while official API access is being arranged.',
        t,
      ),
    ).toBe('t:modpacks.curseforge_unavailable');
    expect(friendlyErrorMessage('curseforge_unavailable', t)).toBe(
      't:modpacks.curseforge_unavailable',
    );
  });

  it('maps access, disk and launch failures', () => {
    expect(friendlyErrorMessage('Access is denied. (os error 5)', t)).toBe(
      't:errors.access',
    );
    expect(friendlyErrorMessage('No space left on device', t)).toBe('t:errors.disk');
    expect(
      friendlyErrorMessage('Could not find or load main class net.minecraft.client.Main', t),
    ).toBe('t:errors.main_class');
  });

  it('passes unrecognized errors through unchanged', () => {
    expect(friendlyErrorMessage(new Error('weird custom failure'), t)).toBe(
      'weird custom failure',
    );
    expect(friendlyErrorMessage('plain string failure', t)).toBe('plain string failure');
  });
});
