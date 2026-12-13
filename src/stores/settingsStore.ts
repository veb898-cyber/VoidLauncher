import { create } from 'zustand';
import { invoke } from '@tauri-apps/api/core';
import { withConfigDefaults } from '../lib/configDefaults';

export interface AppConfig {
  data_dir: string;
  /** Azure client ID — only used by Rust; not editable in the UI. */
  client_id: string;
  default_memory_mb: number;
  max_memory_mb: number;
  default_gc_preset: 'standard' | 'g1gc' | 'zgc';
  default_jvm_args: string[];
  java_path: string | null;
  after_launch_action: 'do_nothing' | 'minimize' | 'close';
  proxy_enabled: boolean;
  proxy_addr: string;
  proxy_port: number;
  /** Use the Windows system proxy instead of the manual address. */
  use_system_proxy: boolean;
  /** Never fall back to a direct connection after a proxy failure. */
  proxy_only: boolean;
  // Kept for config save/load compatibility with the Rust struct
  // (fields are no longer editable in the UI).
  show_snapshots: boolean;
  show_old_versions: boolean;
  /** CurseForge API key — only used by Rust; not editable in the UI. */
  curseforge_api_key: string;
  /**
   * Load the pinned authlib-injector Java agent for Ely.by accounts.
   * Microsoft/offline launches are unaffected.
   */
  elyby_skins_in_game: boolean;
  /** Show the experimental Rooms (multiplayer over Tailscale) interface. */
  rooms_enabled: boolean;
  /** Run the compatibility review when installing new mods. */
  check_mod_compatibility_on_install: boolean;
  /** Run the compatibility review when updating installed mods. */
  check_mod_compatibility_on_update: boolean;
  /** Update the managed Java branch before launching an instance. */
  auto_update_java: boolean;
  /** Show user-facing warnings for confirmed FreeType advisories. */
  freetype_vulnerability_notifications: boolean;
}

export interface JavaInstallation {
  path: string;
  version: string;
  major_version: number;
  is_64bit: boolean;
  vendor: string;
}

interface SettingsState {
  config: AppConfig | null;
  javaInstallations: JavaInstallation[];
  isLoading: boolean;
  /** Reason the last config load failed; cleared on the next successful load. */
  loadError: string | null;

  loadConfig: () => Promise<void>;
  saveConfig: (config: AppConfig) => Promise<void>;
  detectJava: () => Promise<void>;
  detectSystemRam: () => Promise<number>;
}

export const useSettingsStore = create<SettingsState>((set) => ({
  config: null,
  javaInstallations: [],
  isLoading: false,
  loadError: null,

  loadConfig: async () => {
    set({ isLoading: true });
    try {
      const config = await invoke<AppConfig>('cmd_get_config');
      set({ config: withConfigDefaults(config), loadError: null, isLoading: false });
    } catch (e) {
      console.error('Failed to load config:', e);
      set({ loadError: String(e), isLoading: false });
    }
  },

  saveConfig: async (config: AppConfig) => {
    try {
      await invoke('cmd_save_config', { newConfig: config });
      set({ config: withConfigDefaults(config) });
    } catch (e) {
      console.error('Failed to save config:', e);
      // Re-throw so the UI can surface a real failure instead of a fake "saved".
      throw e;
    }
  },

  detectJava: async () => {
    set({ isLoading: true });
    try {
      const installations = await invoke<JavaInstallation[]>('cmd_detect_java');
      set({ javaInstallations: installations, isLoading: false });
    } catch (e) {
      console.error('Failed to detect Java:', e);
      set({ isLoading: false });
    }
  },

  detectSystemRam: async () => {
    try {
      return await invoke<number>('cmd_detect_system_ram');
    } catch (e) {
      console.error('Failed to detect system RAM:', e);
      return 8192;
    }
  },
}));
