import { invoke } from '@tauri-apps/api/core';
import { useLanguageStore } from '../stores/languageStore';

let installerLanguagePromise: Promise<void> | null = null;

/**
 * Resolve the NSIS installer's language choice once before the splash screen
 * reveals the UI, while never overwriting an explicit Settings selection.
 */
export function ensureInstallerLanguage(): Promise<void> {
  if (installerLanguagePromise) return installerLanguagePromise;
  installerLanguagePromise = (async () => {
    try {
      if (localStorage.getItem('voidlauncher.language')) return;
    } catch {
      return;
    }
    try {
      const lang = await invoke<string | null>('cmd_get_installer_language');
      if (lang === 'en' || lang === 'ru') {
        useLanguageStore.setState({ language: lang });
      }
    } catch {
      // Not running under Tauri (preview/dev page): keep the default language.
    }
  })();
  return installerLanguagePromise;
}
