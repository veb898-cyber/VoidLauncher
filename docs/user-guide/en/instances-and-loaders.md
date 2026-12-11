# Instances and Mod Loaders

**English** | [Русский](../ru/instances-and-loaders.md)

[← User Guide](../README.md) · [Documentation index](../../README.md)

An instance is an isolated Minecraft build. It has its own Minecraft version, mod loader, Java settings, content, worlds and configuration, so work on one instance does not change another. This guide covers creating, launching, configuring and managing instances, including the per-instance Java and memory settings.

> **Before you start:** install VoidLauncher and add an account as described in [Installation and first launch](installation.md). Mods, resource packs and shader packs are covered separately in [Mods, Resource Packs and Shader Packs](mods-resourcepacks-shaders.md).

## What an instance is

Each instance is a separate folder with its own game directory. The table below shows what belongs to the instance and what is shared by the launcher.

| Item | Scope |
|---|---|
| Minecraft version | Per instance |
| Mod loader and loader version | Per instance |
| Java path, memory, GC preset, JVM arguments and resolution | Per instance |
| Mods, configs, resource packs and shader packs | Per instance |
| Worlds, server list, screenshots and game logs | Per instance |
| Instance backups | Per instance, stored inside the instance |
| Accounts | Shared by the launcher |
| Language, theme, proxy and update preferences | Shared by the launcher |
| Downloaded game assets, libraries and managed Java runtimes | Shared in the data directory and reused when possible |

The isolation is intentional: two instances can use different Minecraft versions, different loaders and different mod sets without mixing their files.

## Before creating an instance

1. Install VoidLauncher and open it. See [Installation and first launch](installation.md) if needed.
2. Add a Microsoft, Ely.by or offline account on the **Accounts** page. You need an active account to launch the game.
3. Decide which Minecraft version and mod loader you need. The loader must match the mods you plan to install: Fabric mods need Fabric, Forge mods need Forge, and NeoForge mods need NeoForge.
4. Make sure you have enough free disk space and an internet connection for the initial downloads.

## Create an instance

1. Open **Instances** in the sidebar.
2. Select the **+** button in the instance list header.
3. In the **Create Instance** dialog, keep the **New** tab selected.
4. Enter an **Instance Name**. The name must be unique, contain 3–64 characters and must not start with a dot.
5. Choose a **Minecraft Version**.
6. Choose a **Mod Loader**.
7. For Fabric, Forge or NeoForge, select a loader version from the list.
8. Select **Create Instance**.

The launcher downloads the selected version files and prepares the loader. A progress indicator appears in the instance list, and success messages appear when the version files and the loader are ready.

The dialog also has **Modpacks** and **Import** tabs for modpack-based instances. Those are separate workflows and are not covered in this guide.

### Choose the Minecraft version

The version list comes from Mojang. Use the search field to find a version by name, and switch between:

- **Releases** — normal released versions;
- **Snapshots** — development versions;
- **All** — both, plus older versions.

A mod loader may not offer a build for every Minecraft version. If the selected loader has no versions for the chosen Minecraft version, the launcher shows that the loader is unavailable and suggests choosing another loader or Minecraft version.

### Choose the mod loader

| Loader | Use it when | Notes |
|---|---|---|
| **Vanilla** | You do not need mods | No loader version is installed. |
| **Fabric** | You want to use Fabric mods | The loader version must be available for the selected Minecraft version. |
| **Forge** | You want to use Forge mods | The loader version must be available for the selected Minecraft version. |
| **NeoForge** | You want to use NeoForge mods | NeoForge is separate from Forge; use NeoForge builds. |

A mod file built for one loader will not work in an instance that uses another loader. When you download a mod, choose the file that matches both the Minecraft version and the loader of the instance.

### Wait for preparation

Creation has several stages: the instance record, the Minecraft version files and, for a modded instance, the loader. If a download fails, the launcher reports the error and may leave the instance in the list with **Setup incomplete**.

If preparation was interrupted:

1. Open the instance's context menu.
2. If **Finish Setup** is shown, choose it and wait for the launcher to finish preparing the instance.
3. If the problem continues, choose **Verify Files**, run a check and use **Repair** for supported launcher-managed problems.

Do not launch an instance while its preparation is incomplete.

**Example:** for a Fabric playthrough, create an instance, choose a Fabric loader version and then install Fabric mods. If a mod later requires a newer loader version, create a backup, change the loader version in Instance Settings and test the instance.

## Launch an instance

An active account is required. If no account is connected, Home shows **LOG IN** and opens the Accounts page.

You can start an instance in three ways:

1. On **Home**, select **PLAY** on the instance card.
2. On **Home**, select the main **PLAY** button to launch the instance shown on Home.
3. In **Instances**, right-click the instance and choose **Play**.

> The instance details page does not have a separate Play button. Use the Home card, the main Home button or the instance context menu.

These controls are not identical. The **PLAY** button on an instance card starts that card's instance and remains available when its setup is incomplete; finish setup before using it. The main **PLAY** button on Home starts the instance shown on Home and is disabled while a launch is running or that instance's setup is incomplete. **Play** in the Instances context menu starts the selected instance and is disabled while a launch is running, the instance is being installed, or its setup is incomplete.

When the game starts, the launcher may need to prepare Java and download missing files:

1. If no suitable 64-bit Java runtime is available, the launcher opens **Preparing Java** and downloads a managed runtime.
2. The launcher downloads missing game files, assets or libraries.
3. Minecraft starts.

When **Settings → Java & performance → Update Java before launch** is on, VoidLauncher also checks the managed runtime selected for this instance for a newer maintenance release in the **same Java major**. It never upgrades Java 21 to Java 25 (or vice versa). The check uses a short cache, is skipped when another game is running, and falls back to the installed runtime if the update server is unavailable. A custom Java path is never modified.

The first launch can take several minutes. Later launches usually start faster because the files are already present. The launcher updates the last played time and playtime for the instance.

If the instance is marked **Setup incomplete**, finish its preparation before launching. You can also join a server from the instance's **Servers** tab; that launches the same instance with the selected server address.

## Instance settings

Open the settings in one of these ways:

- In **Instances**, right-click the instance and choose **Instance Settings**.
- In the instance details page, select the gear button in the header.

The editor contains these fields:

| Field | What it controls |
|---|---|
| **Instance Name** | The instance name and folder name. Renaming keeps the instance's files and settings. |
| **Notes** | A text note stored with the instance. |
| **Mod loader** | The loader name and version. For modded instances, **Change version…** opens the loader version picker. |
| **Memory (Xms = Xmx):** | The heap size used by this instance, or the global default. |
| **Garbage collector preset** | The GC flags used at launch: global default, Standard, G1GC or ZGC. |
| **JVM Arguments** | Additional JVM flags for this instance. |
| **Java Path** | A Java executable for this instance, or automatic detection when empty. |
| **Resolution** | The game window width and height. Leave both fields empty to use the game's default resolution. |

The instance editor does not change the Minecraft version or switch the loader type after creation. It can change the loader version within the same loader and Minecraft version. Create a new instance if you need a different Minecraft version or a different loader.

Select **Save** when the editor shows unsaved changes. If you close the editor with unsaved changes, the launcher asks whether to stay or close without saving.

### Change the mod loader version

1. Open **Instance Settings**.
2. Select **Change version…** next to the mod loader.
3. In the **Change {loader} version** dialog, review the currently installed version and select another version.
4. Select **Install {version}** and wait for the launcher to download and install it.
5. The instance is updated after a successful installation.

The picker only offers versions for the same loader and Minecraft version. If the new loader installation fails, the previously installed loader remains in place.

Changing the loader version can break mods that require a different loader version. Create a backup before changing it.

### Memory, garbage collection and JVM arguments

The memory control has two modes:

- **Use global default** uses the value from **Settings → Java & performance → Memory Allocation**. Changing the global default affects instances that use the default, including existing ones.
- Turning the toggle off enables the slider for this instance only. The slider starts at 2 GB and cannot exceed the displayed safe maximum, which is based on installed RAM and the global memory limit.

If you change the memory to a value above the current limit, the editor reports it and blocks saving until you lower the value or raise the global limit.

The garbage collector presets are:

| Preset | Use it when | Notes |
|---|---|---|
| **Use global default** | You want the launcher-wide preset | The effective preset is shown in the editor. |
| **Standard** | You want to provide GC flags yourself | No special GC flags are added. |
| **Optimized G1GC (Aikar's)** | Most instances | Works with Java 8 and newer. |
| **Low-latency (Modern ZGC)** | You use Java 17+ and allocate at least 8 GB | ZGC is unavailable below 8 GB in the editor. If the instance later uses Java below 17, the launcher applies G1GC and shows a warning. |

The **JVM Arguments** field shows the global default arguments when the instance has no override. Editing the field stores custom arguments for this instance. The launcher separates arguments by spaces. Use **Restore default arguments** to return to the global defaults.

Use the memory control for the heap size and the JVM Arguments field for additional flags.

### Java for one instance

The **Java Path** field is optional:

- Leave it empty to let the launcher detect a compatible 64-bit Java runtime, using the global Java setting if one is configured.
- Select **Browse** to choose a Java executable for this instance.
- Select **Save** after changing the path.

A per-instance path takes priority over the global path. If the configured path is missing, the launcher can fall back to automatic detection; if it exists but is not a usable or compatible Java, the launcher reports the problem instead of silently replacing it. Clear the field to return to automatic detection.

### Resolution

Enter the width and height in the **Resolution** fields. Leave both fields empty to let Minecraft use its default resolution. Invalid or incomplete values are not saved as a custom resolution.

## Manage existing instances

Right-click an instance in **Instances** to open its context menu. The available actions are:

| Action | What it does | Notes |
|---|---|---|
| **Play** | Launches the instance | Disabled while another launch is running or while the instance is still being prepared. |
| **Finish Setup** | Finishes an interrupted preparation | Shown when the instance has a preparation stage that can be resumed. |
| **Instance Settings** | Opens the instance editor | Name, notes, loader version, memory, GC, JVM arguments, Java and resolution. |
| **Duplicate** | Creates a copy of the instance | You can choose which optional data to copy. |
| **Open Folder** | Opens the instance folder in Explorer | Useful for backups, logs and manual inspection. |
| **Verify Files** | Opens file verification and repair | Checks launcher files and optionally mods, resource packs and shader packs. |
| **Modpack** | Opens the modpack update/repair view | Shown only for instances that have a modpack lock. This is a separate modpack workflow. |
| **Create Backup** | Creates a backup archive | Stored inside the instance; no save dialog. |
| **Restore from Backup** | Restores or deletes an instance backup | Can replace the instance or restore it as a new one. |
| **Export** | Saves the instance as a Prism-compatible `.zip` | Useful for sharing or moving the instance. |
| **Delete** | Permanently deletes the instance | Removes all instance files, including backups stored inside it. |

### Change appearance and notes

Open the instance details page and select the banner or icon square in the top-left corner. The menu offers **Change Banner** and **Change Icon**.

- **Change Banner** opens banner presets, **Upload Image** and, when a banner exists, **Remove Banner**.
- **Change Icon** accepts PNG, JPG, JPEG and ICO files.
- The Home card icon menu provides the same actions but accepts PNG, JPG and JPEG; use the instance details page to set an ICO icon.

The banner and icon are visual only. They do not affect the game. Use **Notes** in Instance Settings for text you want to keep with the instance.

### Duplicate an instance

1. Right-click the instance and choose **Duplicate**.
2. Enter a **New instance name**. The suggested name ends with **Copy**.
3. Choose whether to copy **Worlds (saves)**, **Screenshots** and **Logs and crash reports**.
4. Select **Duplicate**.

Metadata, mods, configs, resource packs and shaders are always copied. The source instance's backup history stays with the source and is not copied. The new instance is independent: changes to it do not affect the original.

### Create and restore backups

**Create Backup** creates an archive inside the instance. It contains the instance metadata and game directory, but excludes logs, crash reports, screenshots and previous backups. A success message confirms when the backup is ready.

To restore:

1. Right-click the instance and choose **Restore from Backup**.
2. Select a backup from the list. Each entry shows its date and size.
3. Choose one of these actions:
   - **Restore as new** creates a new instance with a name you choose and keeps the original instance.
   - **Replace instance** replaces the current instance files with the backup. The confirmation warns that the current files will be deleted; the backup history is kept.
4. To remove a single backup, use the trash button next to it and confirm **Delete backup**.

Close Minecraft before creating or restoring a backup. The launcher refuses whole-instance operations while the game is running. Backups are stored inside the instance, so deleting the instance also deletes its backups.

### Export an instance

1. Right-click the instance and choose **Export**.
2. Choose where to save the `.zip` file. The suggested name is the instance name.
3. Select **Save**.

Export creates a Prism-compatible archive with the instance metadata and game directory. Logs, crash reports and caches are excluded. The instance must be fully prepared; otherwise the export fails with a message to finish setup first.

Export is for sharing or moving an instance to another launcher. Use **Create Backup** when you want to restore the instance inside VoidLauncher.

### Verify files and repair

1. Right-click the instance and choose **Verify Files**.
2. Choose the **Verification scope**: **All**, **Launcher files**, **Mods**, **Resource packs** or **Shader packs**.
3. Choose the **Verification mode**:
   - **Quick** checks existence, size and archive readability.
   - **Deep** compares contents with checksums and may take longer.
4. Select the verification action and review the report.
5. If the report shows repairable issues, select **Repair**. Use **Re-verify** after a repair.

The launcher repairs files it manages. User files such as mods, resource packs and shader packs are checked but are never modified automatically; replace those files manually if they are damaged.

### Delete an instance

1. Right-click the instance and choose **Delete**.
2. Read the confirmation: all files of the instance will be permanently removed.
3. Select **Delete** to confirm.

Deletion cannot be undone. It removes the instance's worlds, mods, configs, screenshots and backups stored inside the instance. Create a backup or export the instance first if you may need it later. Close Minecraft before deleting; the launcher refuses to delete a running instance.

## How instances stay independent

Each instance has its own game directory and settings. Installing a mod in one instance does not install it in another, changing the Java path in one instance does not change the others, and two instances can use different loaders and Minecraft versions.

Global defaults are the exception. If an instance uses the global default for memory, GC or JVM arguments, changing the global setting affects it. Per-instance overrides are not changed. Managed Java runtimes and downloaded game assets are shared in the data directory to avoid duplicate downloads, but the selected runtime and content remain instance-specific.

## Common problems

| Problem | What to do |
|---|---|
| The loader is not available for the selected Minecraft version | Choose another loader or another Minecraft version. Loader versions come from the respective loader service. |
| The instance shows **Setup incomplete** | Use **Finish Setup** from the context menu, then **Verify Files** and **Repair** if needed. |
| The game does not start because of Java | Open **Instance Settings → Java Path** or **Settings → Java & performance**, select a 64-bit Java executable and try again. Check **Terminal → Game Logs** for the error. |
| Backup, restore, export or delete is refused | Close Minecraft and wait for the launcher to finish preparing the instance, then try again. |
| Changing the loader version broke mods | Restore a backup or reinstall mod versions that match the new loader. Create a new instance if you need a different loader type. |
| A new name is rejected | Instance names must be unique, contain 3–64 characters and must not start with a dot. |

## Related guides

- [Installation and first launch](installation.md)
- [VoidLauncher overview](overview.md)
- [Mods, Resource Packs and Shader Packs](mods-resourcepacks-shaders.md)
- [User Guide](../README.md)
- [Documentation index](../../README.md)
