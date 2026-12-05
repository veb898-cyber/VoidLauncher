import { createHash } from 'node:crypto';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { strToU8, zipSync } from 'fflate';

export const MC_VERSION = '1.21.1';
export const LOADER = 'Fabric';
export const LOADER_VERSION = '0.20.1';

export function sha1(bytes) {
  return createHash('sha1').update(bytes).digest('hex');
}

/**
 * Build a small but valid Fabric JAR. Nested JARs are real ZIP entries and are
 * listed in the descriptor's `jars` array so the production metadata parser
 * sees the declared mod entries.
 */
export function fabricJar(descriptor, nested = []) {
  const files = { 'fabric.mod.json': strToU8(JSON.stringify(descriptor)) };
  for (const nestedJar of nested) {
    const bytes = zipSync({
      'fabric.mod.json': strToU8(JSON.stringify(nestedJar.descriptor)),
    });
    files[nestedJar.path] = bytes;
  }
  return Buffer.from(zipSync(files));
}

export function modDescriptor({
  id,
  version,
  name = id,
  depends = {},
  breaks = {},
  jars = [],
}) {
  return {
    schemaVersion: 1,
    id,
    version,
    name,
    depends: {
      fabricloader: '>=0.15',
      minecraft: MC_VERSION,
      ...depends,
    },
    ...(Object.keys(breaks).length > 0 ? { breaks } : {}),
    ...(jars.length > 0 ? { jars: jars.map((path) => ({ file: path })) } : {}),
  };
}

export function writeInstance(dataDir, {
  name,
  mods,
}) {
  const instanceDir = join(dataDir, 'instances', name);
  const modsDir = join(instanceDir, '.minecraft', 'mods');
  const indexDir = join(modsDir, '.index');
  mkdirSync(indexDir, { recursive: true });
  writeFileSync(join(instanceDir, 'instance.json'), JSON.stringify({
    name,
    mc_version: MC_VERSION,
    loader: LOADER,
    loader_version: LOADER_VERSION,
    loader_profile: null,
    memory_mb: null,
    jvm_args: null,
    gc_preset: null,
    java_path: null,
    resolution: null,
    icon: null,
    banner: null,
    created_at: '2026-12-05T00:00:00Z',
    last_played: null,
    play_time_seconds: 0,
    notes: 'Compatibility Review E2E fixture',
  }, null, 2));
  for (const mod of mods) {
    writeFileSync(join(modsDir, mod.filename), mod.bytes);
    if (mod.sidecar !== false) {
      const stem = mod.filename.replace(/\.disabled$/, '').replace(/\.jar$/, '');
      writeFileSync(join(indexDir, `${stem}.voidlauncher.json`), JSON.stringify({
        provider: 'modrinth',
        content_type: 'mod',
        enabled: true,
        installed_at: '2026-12-05T00:00:00Z',
        project_id: mod.projectId,
        project_name: mod.projectName ?? mod.projectId,
        version_id: mod.versionId,
        version_number: mod.versionNumber,
        hash: sha1(mod.bytes),
      }));
    }
  }
  return { instanceDir, modsDir, indexDir };
}

export function writeConfig(dataDir) {
  mkdirSync(dataDir, { recursive: true });
  writeFileSync(join(dataDir, 'config.json'), JSON.stringify({
    data_dir: dataDir,
    client_id: 'c36a9fb6-4f2a-41ff-90bd-ae7cc92031eb',
    default_memory_mb: 1024,
    max_memory_mb: 1024,
    default_gc_preset: 'g1gc',
    default_jvm_args: [],
    config_version: 1,
    java_path: null,
    after_launch_action: 'do_nothing',
    proxy_enabled: false,
    proxy_addr: '127.0.0.1',
    proxy_port: 0,
    use_system_proxy: false,
    proxy_only: false,
    show_snapshots: false,
    show_old_versions: false,
    curseforge_api_key: '',
    elyby_skins_in_game: false,
    rooms_enabled: false,
  }, null, 2));
}
