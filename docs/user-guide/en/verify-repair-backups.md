# Verify, Repair and Backups

**English** | [Русский](../ru/verify-repair-backups.md)

[← User Guide](../README.md) · [Documentation index](../../README.md)

VoidLauncher has several different recovery tools. They do not do the same thing:

- **Verify Files** checks the game and launcher-managed files.
- **Repair** downloads or restores supported launcher-managed files.
- **Restore Missing** restores missing files of a tracked modpack.
- **Restore from Backup** returns an instance or a world to an earlier snapshot.

This guide explains each tool, what data it can change, and how to choose the right one.

> **Before repairing or restoring:** close Minecraft and wait for the launcher to finish installing or preparing the instance. For important instances, create a backup before changing files. Backups are not a substitute for fixing a broken installation, and repair is not a substitute for a backup.

## What Verify Files checks

Open **Instances**, right-click the instance and choose **Verify Files**. The **File Verification** dialog scans the instance and shows a report by category.

| Category | What it checks |
|---|---|
| **Version Data** | The locally stored Minecraft version metadata. |
| **Game (client.jar)** | The Minecraft client JAR. |
| **Libraries** | Minecraft and loader libraries. |
| **Assets** | The asset index and asset objects. |
| **Mod Loader** | The loader profile, generated outputs and loader libraries. |
| **Java** | Whether a compatible Java runtime is available. |
| **Mods and Packs** | Mods, resource packs and shader packs in the instance. |

Verify Files does **not** inspect world saves, screenshots, server lists, `options.txt` or arbitrary configuration files. Content checks cover the `mods`, `resourcepacks` and `shaderpacks` folders.

The scan is offline: it does not download files and does not modify the instance. Missing files, size mismatches, failed checksums and unreadable archives are reported as issues. User content that cannot be proven against a trusted checksum is reported as unverified, not as valid.

### Verification scope

Choose one of these scopes:

| Scope | What is scanned |
|---|---|
| **All** | Launcher-managed files and user content. |
| **Launcher files** | Version data, game JAR, libraries, assets, loader and Java. |
| **Mods** | Only the `mods` folder. |
| **Resource packs** | Only the `resourcepacks` folder. |
| **Shader packs** | Only the `shaderpacks` folder. |

Content-only scopes do not check launcher files and have nothing that Repair can fix. Repair is always limited to launcher-managed files.

### Quick and Deep modes

| Mode | What it proves |
|---|---|
| **Quick** | Checks existence, size and archive readability without hashing every file. |
| **Deep** | Compares contents with trusted checksums and may take longer. |

Use **Quick** for a routine check and **Deep** when you suspect corruption or a download problem. Deep mode is the stronger check, but it still cannot prove a file whose source provides no trusted checksum.

For mods, resource packs and shader packs, a saved sidecar hash is a local fingerprint. It can detect a later change to the same file, but it does not prove that the file came from the publisher.

## What Repair does

Repair is available when the report contains **Repairable issues**. It re-downloads and restores launcher-managed files that failed verification:

- missing version metadata and the client JAR;
- missing or corrupt libraries;
- missing or corrupt assets and the asset index;
- the loader profile and supported loader generation files;
- a missing compatible Java runtime.

Repair does **not** delete or replace mods, resource packs, shader packs, worlds, screenshots or user configuration files. User-content issues are counted separately and are never repaired automatically. If the report contains only content issues, the Repair button is unavailable; the dialog shows the user-content count and the note that user files are never modified automatically.

Repair uses the network for missing files and can change shared files in the launcher data directory, such as versions, libraries, assets and managed Java. Other instances that use the same shared files can be affected by that repair, but their instance-specific mods, configs and worlds are not changed.

### The Repair process

1. Close Minecraft and wait for any installation or preparation to finish.
2. Open **Verify Files** and run the desired scope and mode.
3. Review **Repairable issues** and **User files needing attention**.
4. Select **Repair** if repairable launcher-managed files are listed.
5. Follow the progress messages.
6. Read the repair result: repaired files, failures and error details.
7. The launcher automatically verifies the instance again after Repair. Use **Re-verify** if you want to run the scan manually.

Repair refuses to run while the instance is starting, running or still being prepared. Close the game and wait for setup to finish.

### If Repair fails or finishes partially

Repair can finish with some files repaired and some failures listed. This is not a reason to delete the instance.

- Check the internet connection, proxy settings and free disk space.
- Retry Repair after the network or disk problem is resolved.
- Use **Re-verify** to see whether the remaining files are still missing or corrupt.
- Open **Terminal → Launcher Logs** for the detailed error.
- If the same files keep failing, create a bug report with the verification result and launcher log.

Do not delete the instance folder or shared `libraries`, `assets` or `versions` folders to force a repair. That can break other instances and remove data that the launcher needs.

## Verify / Repair vs Restore Missing

| Tool | What it restores | Effect on version | User content |
|---|---|---|---|
| **Verify Files** | Nothing; it only reports | None | Read-only report |
| **Repair** | Launcher-managed game, loader and Java files | None | Never modified automatically |
| **Restore Missing** | Missing files of a tracked Modrinth modpack; paused for CurseForge packs while its integration is unavailable | None | Existing files are skipped |
| **Restore from Backup** | A whole instance or a whole world from a snapshot | Returns to the version in the snapshot | Reverts included files |

**Restore Missing** is the **Modpack** action described in [Modpacks](modpacks.md). It restores pack-managed files that are absent. It is not a checksum repair: a present but modified or corrupt file is skipped. **Verify Files** can confirm that a user file is damaged, but **Repair** never changes user content. If you are sure a pack-managed file is damaged and not an intentional edit, remove it and run **Restore Missing** again, or replace the file manually. For CurseForge packs, **Restore Missing** is paused while official API access is being arranged; installed files are not changed.

Use **Restore Missing** when a tracked modpack is missing mods or overrides. Use **Verify Files / Repair** when the game, loader, libraries, assets or Java are missing or damaged. Use a backup when you need to return to an earlier state.

## Instance backups

### Create an instance backup

1. Open **Instances**.
2. Right-click the instance and choose **Create Backup**.
3. Wait for the success message.

There is no backup dialog and no include/exclude choice. The launcher creates an archive with an automatic timestamp and stores it inside the instance.

### What an instance backup includes

The archive contains the instance metadata and the instance's `.minecraft` directory. It excludes:

- logs and crash reports;
- screenshots;
- previous backups;
- temporary `.voidlauncher-old` files.

It does **not** include launcher accounts, launcher-wide settings, shared game assets or libraries, managed Java runtimes or other instances. It is an instance backup, not a full launcher backup.

The archive is an ordinary ZIP file and is not encrypted. It can be large. Protect the instance folder and do not publish backups containing private data.

### Restore an instance backup

1. Right-click the instance and choose **Restore from Backup**.
2. Select a backup from the list. The list shows dates and sizes.
3. Choose one of these actions:
   - **Restore as new** creates a new instance with a name you choose. The original instance remains.
   - **Replace instance** replaces the current instance files with the backup. The confirmation warns that the current files will be deleted; the backup history is kept.
4. Confirm the action.

**Restore as new** requires a name that is not already used by another instance. If the name exists, choose another one.

Close Minecraft before restoring. The launcher refuses whole-instance operations while the game is running.

### Delete an instance backup

Use the trash button next to a backup in **Restore from Backup** and confirm **Delete backup**. Deletion cannot be undone.

### Instance backup risks

- Backups are stored inside the instance. Deleting the instance also deletes its backups.
- Duplicating an instance does not copy its backups; the backup history stays with the original instance.
- A backup stored only on the same disk is not protection against disk failure. Copy important backups elsewhere.
- The backup does not include accounts or launcher settings. After restoring, sign-in and launcher preferences are not rolled back.
- A restore replaces included files with the snapshot. Changes made after the backup are lost from the restored copy.
- Backups are not encrypted; treat them as private data.

## World backups

### Create a world backup

1. Open the instance's **Worlds** tab.
2. Find the world and select the **Backup** button.
3. Wait for the success message.

There is no dialog and no include/exclude choice. The launcher creates a timestamped ZIP archive of the world folder.

### What a world backup includes

A world backup contains the contents of that world's save folder. It does not include the instance's mods, configuration, resource packs, shader packs, screenshots or launcher settings. Use an instance backup when you need the whole instance.

### Restore a world backup

1. Open the instance's **Worlds** tab.
2. Select **Restore** on the world.
3. Select a backup from the list.
4. Choose one of these actions:
   - **Restore as new** extracts the backup under a new world name and keeps the current world.
   - **Replace world** replaces the current world. The confirmation warns that the current world will be deleted.
5. Confirm the action.

**Restore as new** requires a world name that does not already exist. If the name exists, choose another one.

The launcher extracts a world backup into a temporary folder before swapping it into place. If extraction fails, the current world is kept. Close Minecraft before creating or restoring a world backup; the launcher refuses operations on a running instance.

### Delete a world backup

Use the trash button next to a backup in the restore dialog and confirm **Delete backup**. Deletion cannot be undone.

### World backup risks

- World backups are stored inside the instance under `.backups/worlds/<world>/`.
- Renaming or copying a world does not move or copy its existing backups; they remain under the old world name.
- Deleting a world removes it from the list but leaves its backup archives on disk. The launcher has no Restore action for a world that is no longer listed; create a backup before deleting a world.
- Deleting the instance deletes its world backups.
- A world backup contains only that world. It does not restore mods, configs or other worlds.
- Backups are not encrypted and may contain private builds, signs, maps or player data.

## Where backups are stored

| Backup | Default location |
|---|---|
| Instance backup | `<instance>/.backups/instances/` |
| World backup | `<instance>/.backups/worlds/<world>/` |

Use **Open Folder** on the instance to inspect the instance folder. Do not move or rename backup files manually; the restore dialogs expect the launcher's backup layout.

## Choosing the right recovery tool

| Situation | Tool |
|---|---|
| The game reports missing libraries, assets, client JAR, loader files or Java | **Verify Files**, then **Repair** |
| A tracked modpack is missing mods or overrides | **Restore Missing** in the **Modpack** dialog |
| A mod or resource pack is present but corrupt | **Verify Files** to confirm, then replace the user file manually |
| You need to undo an update or a bad configuration change | **Restore from Backup** for the instance, or restore a world backup |
| A world was damaged | **Restore** the world from its world backup |
| A world was deleted | The launcher has no **Restore** action for a world that is no longer listed. Its ZIP archives may remain under `.backups/worlds/<world>/`; create a backup before deleting a world. |
| You need a copy before a risky change | **Create Backup** for the instance or the world |

## Common problems

| Problem | What to do |
|---|---|
| Verification fails or reports unverified files | Run **Deep** mode. A file without a trusted checksum cannot be fully proven; it is not automatically considered corrupt. |
| Verify finds user-content issues but Repair is unavailable | Repair only handles launcher-managed files. Replace or reinstall the mod, resource pack or shader pack. |
| Repair keeps failing | Check the internet, proxy, disk space and file permissions. Read **Terminal → Launcher Logs**. Do not delete shared game folders. |
| A backup does not appear in the restore list | Check that you opened the correct instance or world and that the backup file is still inside its `.backups` folder. |
| Restore as new rejects the name | Choose a name that is not already used by another instance or world. |
| A backup is missing after deleting an instance | Backups are stored inside the instance; deleting the instance deletes them. |
| The backup is too large or disk space is low | Backups are ZIP files. Free space or copy important backups elsewhere; do not delete the only copy. |
| The launcher refuses backup or restore | Close Minecraft and wait for installation/preparation to finish. |

## Related guides

- [Instances and Mod Loaders](instances-and-loaders.md)
- [Modpacks](modpacks.md)
- [Troubleshooting](troubleshooting.md)
- [User Guide](../README.md)
- [Documentation index](../../README.md)
