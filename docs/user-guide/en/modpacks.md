# Modpacks

**English** | [Русский](../ru/modpacks.md)

[← User Guide](../README.md) · [Documentation index](../../README.md)

A modpack is a curated Minecraft setup: a selected Minecraft version, a mod loader, a list of mods and a set of configuration files. VoidLauncher installs a modpack as an isolated instance, so it does not mix with your other builds.

This guide covers the Modrinth and ATLauncher catalogs, local imports, updates, restoring missing files, verification, export and common limitations. CurseForge integration is temporarily unavailable while official API access is being arranged.

> **Before you start:** read [Instances and Mod Loaders](instances-and-loaders.md) for instance management and [Installation and first launch](installation.md) for the initial setup. Before updating or repairing a pack, create an instance backup.

## What a modpack is

| | Modpack | Instance | Mod |
|---|---|---|---|
| **What it is** | A curated collection of mods, configs and sometimes resource packs for a specific Minecraft version and loader | An isolated Minecraft build managed by VoidLauncher | One mod file that adds or changes game content |
| **Contains** | A pack manifest, mod list, configuration and overrides | A Minecraft version, loader, settings, content and worlds | A single `.jar` |
| **Installed as** | A new instance | A new or existing build | Content inside one instance |
| **Updates** | Only for tracked catalog packs from Modrinth; CurseForge pack updates are paused while its integration is unavailable | Through the instance tools | Through the content update check |

A regular instance can be assembled manually. A modpack adds a pack manifest and, for catalog-installed Modrinth and CurseForge packs, update tracking. CurseForge tracking data is preserved, but its update and restore actions are paused while the integration is unavailable. A single mod is only one part of a modpack.

## Modpack catalog

Open **Instances**, select **+**, then open the **Modpacks** tab. The catalog opens as a full-window view over the Instances page; **Back** returns to the Create Instance dialog. The catalog has three tabs:

- **Modrinth**
- **CurseForge** (temporarily unavailable)
- **ATLauncher**

The search field filters the catalog. Type a query and press Enter; use the clear button to reset the search. Select a modpack card to open its details.

### Supported sources

| Source | Catalog | Pack format | Update tracking |
|---|---|---|---|
| **Modrinth** | Yes | `.mrpack` | Yes, for catalog-installed packs |
| **CurseForge** | Temporarily unavailable while official API access is being arranged | `.zip` | Stored for installed packs; update and restore actions are paused |
| **ATLauncher** | Yes | `.zip` | No pack lock; the Modpack update action is not available |
| **Local file** | Through **Import** | `.zip` or `.mrpack` | No pack lock; updates are not tracked |

CurseForge integration is temporarily unavailable while official API access is being arranged. Modrinth and ATLauncher remain available, and installed CurseForge packs stay on disk and remain launchable. Existing pack tracking data is preserved.

### Search and inspect a modpack

1. Open **Instances**, select **+**, then open the **Modpacks** tab.
2. Choose **Modrinth** or **ATLauncher**. The **CurseForge** tab stays visible but shows the temporary unavailability message.
3. Type a name in the search field and press Enter.
4. Select a card to open the detail panel.
5. Review the pack name, description and available versions.
6. For ATLauncher, the detail panel also shows the Minecraft version, loader and mod count.
7. For ATLauncher, use the **Minecraft** filter when more than one version is available.
8. Select the version you want. ATLauncher marks its recommended version.

The version list shows the Minecraft versions, release date and file size where the source provides them. The **Recommended** badge is shown for ATLauncher versions that the source marks as recommended.

### Install a modpack

1. Select the modpack and version.
2. Enter an **Instance name** in the field below the version list. The launcher suggests a name and appends a number in parentheses, for example `Name (2)` or `Name (3)`, when an instance with that name already exists.
3. Select **Install**.
4. Follow the progress panel. It reports indexing, extraction, mod downloads, game files and assets.
5. Use **Pause** to stop the current installation and **Resume** to continue it.
6. When installation finishes, the new instance appears in **Instances**. VoidLauncher does not open it automatically.

A catalog installation always creates a new instance. It does not update or reinstall an existing instance. Use a unique name; an empty name is rejected, and a duplicate name produces an installation error.

### If installation is partial or fails

A pack can be installed partially when some files cannot be downloaded. The **Import finished partially** panel shows how many files were installed and lists the failed files with reasons.

- Select **Retry download** to retry files that have provider IDs and are marked retryable.
- If some manifest entries have no file IDs, they cannot be downloaded automatically; the panel reports how many must be added manually.
- Select **Dismiss** to close the panel. The instance already exists and can be launched; missing game files may be downloaded on first launch.
- If the install command fails before creating an instance, an error is shown. Check the internet connection and free disk space, then try again with a unique name.
- If an instance remains in the list with **Setup incomplete**, use **Finish Setup** from its context menu and then **Verify Files** or **Repair** if needed.

## Import a modpack

Use **Import** when you already have a modpack archive instead of a catalog entry.

1. Open **Instances**.
2. Select the **+** button in the instance list header.
3. Choose the **Import** tab.
4. Select **Select Modpack File** and choose a `.zip` or `.mrpack` file.
5. Wait while the launcher analyzes the archive.
6. Review the detected pack name, format, Minecraft version, loader and summary.
7. Enter the instance name if needed.
8. Select **Import**.

The import creates a new instance. It does not update, replace or reinstall an existing instance. If the name already exists, choose another name.

### Supported import formats

| Format | File | Detected by |
|---|---|---|
| **Prism / MultiMC** | `.zip` | `instance.cfg` and `mmc-pack.json` |
| **Modrinth** | `.mrpack` | `modrinth.index.json` |
| **CurseForge / FTB** | `.zip` | `manifest.json` |
| **ATLauncher** | `.zip` | ATLauncher `instance.json` data |

An unrecognized archive is rejected with a message listing the supported formats. Local imports do not create a pack lock, so imported packs are not tracked by the **Modpack** update and restore action. Manage them as regular instances.

CurseForge/FTB archives require the CurseForge integration, so their import is paused while official API access is being arranged.

If an import finishes partially, the same **Import finished partially** panel appears. Retry the missing files, add files without provider IDs manually, or dismiss the panel and use the instance; some game files may be downloaded on first launch.

## Export a modpack instance

There is no separate **Export modpack** action in the Modpacks catalog. To export an installed modpack instance:

1. Open **Instances**.
2. Right-click the instance and choose **Export**.
3. Choose where to save the `.zip`.
4. Select **Save**.

The result is a Prism-compatible instance archive with the instance metadata and game directory. Logs, crash reports and caches are excluded. The instance must be fully prepared.

This is not a Modrinth `.mrpack` or CurseForge pack archive, and it does not preserve catalog update tracking. Importing the exported file creates a regular Prism-style instance, not a tracked modpack. Use **Create Backup** for an in-launcher restore, and use the original pack source when you need a provider-native archive.

## Update or restore an installed modpack

Catalog-installed Modrinth and CurseForge packs can have a pack lock. For these instances, the **Modpack** action appears in the instance context menu. CurseForge packs keep their lock and installed files, but **Update** and **Restore Missing** are paused while the integration is unavailable.

### What the Modpack action shows

Open **Instances**, right-click the instance and choose **Modpack**. The dialog shows:

- the pack name and its Minecraft version/loader;
- the installed version and the latest version;
- whether the pack is up to date;
- warnings when the release channel or version order cannot be determined;
- **Update** and **Restore Missing** actions.

For CurseForge packs these actions are disabled while the integration is unavailable; no installed files are changed.

The **Modpack** action is not shown for ATLauncher packs or local imports because they have no pack lock. It is also unavailable if update tracking could not be saved during installation.

Both **Update** and **Restore Missing** start immediately; there is no separate confirmation dialog. Create a backup before using either action.

### Update a pack

1. Create a backup of the instance.
2. Open the instance context menu and choose **Modpack**.
3. Wait for the version check.
4. Select **Update**.
5. Follow the progress messages. The launcher downloads the new pack, updates pack-managed mods and overrides, and then applies the changes.

The update moves the pack to the latest version in the installed release channel. It requires the same Minecraft version and loader as the current instance. If the new pack version targets another Minecraft version or loader, the launcher stops and tells you to install it as a new instance.

An update can add, update or remove pack-managed mods and can replace configuration files that the new pack version changes. For older locks, the launcher may keep some existing configuration files when it cannot prove whether they contain your edits; it reports how many files were kept. This is not a general guarantee that custom changes survive. Back up before updating.

If the pack is already up to date, **Update** is unavailable. If the launcher cannot determine the release channel or version order, it shows a warning and automatic updates are disabled to avoid a downgrade or channel switch. Install the desired version as a new instance from an available catalog instead.

### Restore missing files

1. Open the instance context menu and choose **Modpack**.
2. Select **Restore Missing**.
3. Follow the progress messages.

**Restore Missing** restores pack-managed files that are missing from the instance. It does not update the pack version, does not rewrite the pack lock and does not intentionally delete unrelated files. Files that are already present are skipped, so it is not a checksum repair for a modified or corrupt file that still exists.

For a damaged file that is present, **Verify Files** can confirm the problem, but **Repair** does not change user content. If the file belongs to a tracked pack and you are sure it is damaged and not an intentional edit, remove it and run **Restore Missing** again; otherwise replace the file manually. **Restore Missing** is for missing pack content, not a full reinstall.

### Verify files and Repair

The instance's **Verify Files** action is separate from the modpack actions:

- It checks launcher files and optionally mods, resource packs and shader packs.
- **Repair** restores supported launcher-managed problems.
- User files such as mods, resource packs and shader packs are checked but are never modified automatically.

Use **Verify Files** when files may be corrupt. Use **Restore Missing** when pack-managed files are absent. Use **Update** when a newer pack version is available.

### Update vs reinstall vs repair vs import

| Operation | What it does | Changes the pack version? | Changes mods/configs? | Guarantees custom changes? |
|---|---|---|---|---|
| **Update** | Moves a tracked pack to a newer version in the same channel | Yes | Adds/removes pack-managed mods and updates changed overrides | No; back up first |
| **Restore Missing** | Restores missing pack-managed files | No | Restores only missing files; existing files are skipped | It leaves existing files in place, but it is not a general merge |
| **Verify Files / Repair** | Checks file integrity and repairs supported launcher-managed problems | No | Does not automatically modify user content | No; user files require manual replacement |
| **Reinstall** | No separate in-place action exists | No | A catalog install creates a new instance | No |
| **Import** | Creates a new instance from a local pack archive | No | Creates a new instance; does not touch the existing one | No; it is not an update |

There is no dedicated **Reinstall** button. To use a different version or release channel, install it as a new instance from the catalog. To reuse the same name, remove the old instance first after creating a backup.

## Manage installed modpacks

Installed modpacks are regular instances. Use the instance context menu for **Open Folder**, **Verify Files**, **Create Backup**, **Duplicate**, **Export** and **Delete**. See [Instances and Mod Loaders](instances-and-loaders.md) for the full management flow.

The **Modpack** action only appears for tracked catalog packs. ATLauncher packs and local imports are managed as ordinary instances and do not have pack update tracking.

## Compatibility and limitations

- Only the Vanilla, Fabric, Forge and NeoForge loaders are supported. A pack that requires Quilt cannot be installed or launched as intended.
- A pack update cannot migrate an instance to another Minecraft version or loader. Install such a version as a new instance.
- ATLauncher catalog packs and local imports are not tracked by the **Modpack** action.
- Exporting an instance as a Prism-compatible `.zip` does not preserve catalog update tracking.
- A pack update can change or remove pack-managed files. Custom mods, configuration edits and other user changes are not guaranteed to survive; create a backup.
- **Restore Missing** restores absent files. It does not replace a present but modified or corrupt file.
- Catalog availability, pack metadata and download URLs depend on Modrinth, CurseForge and ATLauncher. A temporary service or network problem can interrupt installation or updates. CurseForge catalog, install and update requests are paused while official API access is being arranged.
- An installation or update can finish partially. Review the report and retry the missing files instead of assuming the pack is complete.

## Common problems

| Problem | What to do |
|---|---|
| The catalog is empty or does not load | Check the internet connection, press Enter to search again or switch to another catalog tab. |
| The **CurseForge** tab shows a temporary unavailability message | This is expected while official API access is being arranged. Use Modrinth or ATLauncher; installed CurseForge packs remain on disk and launchable. |
| The install button does not start | Enter a non-empty instance name. If the name is already used, choose a unique name. |
| Installation is paused | Select **Resume**. If it still does not continue, check the network and free disk space, then retry. |
| The pack was installed partially | Use **Retry download**, add files without provider IDs manually, or dismiss the report and launch the instance. Missing game files may be downloaded on first launch. |
| **Update** is unavailable | The pack may already be up to date, the version check may have failed, or the release channel/version order could not be determined. Read the status message. |
| The update requires another Minecraft version or loader | Install the desired pack version as a new instance. In-place migration is not supported. |
| **Restore Missing** does not fix a corrupt file | **Verify Files** can confirm the damage, but **Repair** does not change user content. Remove the damaged pack file and run **Restore Missing** again, or replace it manually. Restore Missing only restores absent files. |
| An ATLauncher pack or local import has no **Modpack** action | These packs are not tracked. Manage them as regular instances. |
| The game does not start after an update | Use **Verify Files** and **Repair**, check **Terminal → Game Logs**, and restore the instance backup if needed. |
| Custom configs or mods changed after an update | Restore the backup or reapply the changes. Updates do not guarantee that custom changes survive. |

## Related guides

- [Instances and Mod Loaders](instances-and-loaders.md)
- [Mods, Resource Packs and Shader Packs](mods-resourcepacks-shaders.md)
- [Installation and first launch](installation.md)
- [VoidLauncher overview](overview.md)
- [User Guide](../README.md)
- [Documentation index](../../README.md)
