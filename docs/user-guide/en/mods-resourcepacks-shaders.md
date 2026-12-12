# Mods, Resource Packs and Shader Packs

**English** | [Русский](../ru/mods-resourcepacks-shaders.md)

[← User Guide](../README.md) · [Documentation index](../../README.md)

VoidLauncher manages three kinds of game content for each instance: mods, resource packs and shader packs. They are installed in different folders and are activated in different ways. This guide explains the difference, then shows how to browse, install, enable, update and remove each type.

> **Before you start:** create an instance with the Minecraft version and mod loader you need. See [Instances and Mod Loaders](instances-and-loaders.md) and [Installation and first launch](installation.md). Close Minecraft before adding or removing mods. Create a backup before large content changes.

## What the three content types are

| Type | What it changes | File types | Loader required? | How it is activated |
|---|---|---|---|---|
| **Mod** | Adds or changes gameplay, items, blocks, UI, performance or other code | `.jar` | Yes, a matching mod loader | ON checkbox; restart the game |
| **Resource pack** | Changes textures, models, sounds, language files and other visual or audio assets | `.zip` or a folder with `pack.mcmeta` at its root | No | ON checkbox and priority order; press F3 + T or restart |
| **Shader pack** | Changes lighting, shadows, water, sky and other rendering effects | `.zip` or a folder with `shaders/` or `shaderpack.mcmeta` at its root | A compatible shader mod, such as Iris or Oculus | Enable the file, then select the shader in the shader mod inside Minecraft |

A mod built for Fabric will not work in a Forge or NeoForge instance, and a Forge mod will not work in a Fabric instance. Resource packs work without a mod loader, but they still need to match the Minecraft version closely enough for the game to read them. Shader packs do not work on their own: the instance needs a compatible shader mod and a GPU/driver that can run the selected shader.

## Where content is managed

Open an instance and use the **Mods**, **Resource Packs** or **Shader Packs** tab. Each tab manages only that instance's content.

The installed-content list shows an ON checkbox, the content name, version and provider. Use the search field to filter the list and **Refresh** to reread the folder. Select rows with a click; hold Ctrl to select several.

| Control | What it does |
|---|---|
| **Download mods / Download resource packs / Download shader packs** | Opens the content catalog. Choose **Modrinth** or **CurseForge**. |
| **Add File** | Imports one or more local files. Mods must be `.jar`; packs must be `.zip`. |
| **Add Folder** | Imports a resource pack or shader pack folder. This button is not shown for mods. |
| **Check for updates** | Checks the selected files, or all files when nothing is selected. |
| **Enable / Disable** | Toggles the selected content. |
| **Remove** | Permanently deletes the selected files from the instance. |
| **Move up / Move down** | Changes resource-pack priority. Only available for one selected, enabled resource pack. |
| **Export list** | Exports the installed mod list. Shown only on the Mods tab. |
| **Open Folder** | Opens the instance's content folder. |

You can also right-click a row for a context menu with **Enable/Disable**, **Move up/Move down** (resource packs) and **Remove**.

## Mods

### Browse and install mods from a catalog

1. Open the instance's **Mods** tab.
2. Select **Download mods**.
3. At the top of the catalog, choose **Modrinth** or **CurseForge**.
4. Browse the popular projects or type a query and select **Find**. Use **Downloads**, **Newest** or **Oldest** to sort the results.
5. Select a project to open its details. Read the description and choose a version, or select **Add** to use the latest compatible version.
6. Repeat for other mods. The selected items appear in the bar at the bottom.
7. Select **Confirm**.
8. Review the **Confirm Mods** screen. It lists the selected mods and their dependencies.
9. If needed, use **Change version** or remove an item with its remove button. Use **Resolve conflicts** when the launcher offers a version change.
10. Review the **Pre-install compatibility review** and select **Install**.
11. Keep the download window open until installation finishes, then select **Done**.

The catalog uses the instance's Minecraft version and, for mods, its mod loader. The **Add** button shows **Added** for an item already in the selection and **Installed** for an item already present in the instance. If no compatible version is found, the launcher reports it; try another version, another catalog or a local file.

The confirmation screen has these parts:

- **Mods** — the projects you selected directly.
- **Dependencies** — required projects added to the install plan. Each dependency shows which mod requires it.
- **Dependency conflicts** — version or compatibility conflicts. Install is unavailable until the conflicts are resolved.
- **Unresolved dependencies** — a warning that a required dependency could not be resolved. Installation may still be possible, but the mod may not work.
- **Pre-install compatibility review** — checks the selected plan against installed mods and known metadata. The compatibility section below explains its statuses and limits.

#### Catalog sources

| Source | Notes |
|---|---|
| **Modrinth** | The default catalog. |
| **CurseForge** | Community catalog with mods, resource packs, shader packs and modpacks. |

### Install a mod from a file

1. Open the **Mods** tab.
2. Select **Add File** and choose one or more `.jar` files, or drag the files onto the content area.
3. If the launcher finds identical content, it offers **Install anyway** or lets you cancel.
4. If a file with the same name but different content exists, choose **Replace** or **Keep both**.
5. After installation, the mod appears in the list. Use the ON checkbox if it is not enabled.

Mods must be `.jar` files. A folder cannot be imported as a mod. A local mod must match the instance's Minecraft version and loader; the launcher can copy the file, but it cannot make an incompatible mod work.

### Enable, disable and remove mods

- The **ON** checkbox enables or disables a mod. A disabled mod stays in the instance folder but is not loaded by the game.
- Select several rows and use **Enable** or **Disable** to change them together.
- Use **Remove** to delete the selected files. The confirmation warns that they will be permanently deleted from the instance. Catalog content can be downloaded again; a local file is gone unless you have another copy.
- Removing a mod does not automatically remove its dependencies. Remove unused dependencies separately.

Restart Minecraft after changing mods.

**Example:** for a Fabric instance, choose the Fabric file of a mod, keep its required library in the install plan and install both. If two resource packs later change the same textures, put the preferred pack above the other one.

### Update mods

1. Select the mods you want to check, or clear the selection to check the whole tab.
2. Select **Check for updates**.
3. If updates are found, the **Updates Available** window lists each old and new version.
4. Select **Update** for one item or **Update All** for the batch.
5. For mods, review the **Update review** compatibility report, then confirm **Update** or **Update all**.
6. Keep the window open while the files are downloaded.

If you close the window during an update, the launcher asks for confirmation and can stop after the current file. A partial update may produce an error summary; review the remaining updates and try again.

Update checks work best for content installed from a catalog, because the launcher needs provider metadata to find the project and its newer files. A local file may not be recognized as an updatable project.

### Compatibility checks and their limits

The catalog already filters mods by the instance's Minecraft version and loader. In the installed list, the launcher can also show a compatibility badge for mods whose provider identity it can verify:

- a red X means **No compatible version for {target}** — the provider has no version for the instance's Minecraft version and loader;
- a yellow warning means **Compatibility with {target} not verified** — the loader is supported, but no build for the exact Minecraft version was confirmed;
- no badge can mean compatible, unknown, or not enough provider metadata. The absence of a badge is not a guarantee.

The pre-install review checks the complete install plan for known dependencies, declared incompatibilities, duplicate mod identities and loader support. Its status can be:

- **Incompatibility found** — review the details and change or remove the affected mods;
- **A compatibility problem is possible** — the available metadata suggests a risk but cannot confirm it;
- **Could not fully check compatibility** — information is missing; this does not mean the mods are incompatible;
- **No known compatibility problems found** — the known checks passed, but this is not a runtime guarantee.

Each problem is shown as a compact row with its type, the affected mods and a short description. Select the **?** button on a row to open a detailed explanation: what was found, which mods and versions are affected, why the analyzer reported it, and what can be done. Confirmed, possible and unverified results use different wording, and update reviews show the currently installed version separately from the new one. Warnings about a file that could not be verified are file problems, not confirmed mod conflicts.

If a confirmed warning remains, the review offers **Continue installation despite this warning**. The warning states that the mod may fail to launch or work incorrectly. Use it only when you understand the risk.

Compatibility checks have limits:

- They depend on metadata published by mod projects and providers. Missing or incomplete metadata produces an unverified result.
- Local files may not have a verified project identity, so they may not receive a badge or a full review.
- A mod can still conflict at runtime because of an interaction the metadata does not describe.
- Changing the loader version or Minecraft version can invalidate a previous compatibility result.
- The launcher does not launch the game to test the mod combination.

### Compatibility check settings

Open **Settings → General → Mods and compatibility** to choose the two compatibility reviews independently:

- **Check compatibility when installing mods** — default on; applies to new catalog mods and their dependencies.
- **Check compatibility when updating mods** — default on; applies when replacing an installed mod version.

Turning one off does not turn off the other. Both settings apply immediately after saving. They only control compatibility findings: checksums, file integrity, safe archive extraction, path checks, metadata validation and transactional installation remain active. A metadata or checksum failure can still stop an install.

Check the mod's project page and keep a backup before large changes.

### Export the mod list

1. Open the **Mods** tab.
2. Select **Export list**.
3. Choose a format: **HTML**, **Markdown**, **Plain text**, **JSON**, **CSV** or **Custom**.
4. Optionally include **Version**, **Authors**, **URL**, **File name** and **Enabled state**.
5. Review the result, then use **Copy** or **Save**.

The export covers the complete installed mod list, including disabled mods. It is not limited to the current selection or search results. For a custom format, the dialog provides a template and variables.

## Resource packs

### Install resource packs

1. Open the instance's **Resource Packs** tab.
2. Select **Download resource packs** and use the same Modrinth catalog flow: choose a project, choose a version, add it and confirm the installation.
3. To install a local pack, use **Add File** for a `.zip`, **Add Folder** for an unpacked pack, or drag the file or folder onto the content area.
4. If the pack is installed but not enabled, the launcher offers **Enable** or **Later**.

A resource pack must contain `pack.mcmeta` at its root. Resource packs do not require Fabric, Forge or NeoForge, but the pack must be compatible with the Minecraft version. If the catalog has no compatible version, try another catalog or install a local copy.

### Enable, disable and reorder resource packs

- Use the **ON** checkbox to enable or disable a pack. Disabled packs stay installed but are not applied.
- The top enabled pack has the highest priority. When several packs change the same file, the higher pack wins.
- Enabling a pack places it at the top of the enabled list.
- Select one enabled pack and use **Move up** or **Move down** in the right panel or the context menu. Disabled packs are sorted separately and must be enabled before their priority can be changed.
- If Minecraft is already running, press **F3 + T** to reload resource packs or restart the game.

Resource-pack conflicts are resolved by order, not by merging the packs. Put the pack that should override the others above them.

### Update and remove resource packs

**Check for updates** works for resource packs as well. Resource-pack updates replace the file; they do not open the mod compatibility review. **Remove** permanently deletes the selected pack from the instance; catalog packs can be downloaded again.

## Shader packs

### Install shader packs

1. Open the instance's **Shader Packs** tab.
2. Select **Download shader packs** and use the catalog: choose a project, choose a version, add it and confirm.
3. To install a local pack, use **Add File** for a `.zip`, **Add Folder** for an unpacked pack, or drag it onto the content area.
4. Enable the pack with the **ON** checkbox.

A shader pack must contain `shaders/` or `shaderpack.mcmeta` at its root. The launcher validates the archive or folder when importing it locally.

### Requirements and activation

Shader packs are not resource packs. They change rendering and require a compatible shader mod in the instance:

- Install a shader mod such as **Iris** or **Oculus**, depending on the loader and Minecraft version, from the **Mods** tab. The launcher does not install the shader mod automatically.
- The shader mod must support the instance's Minecraft version and loader.
- The GPU and driver must be able to run the selected shader. Shaders can significantly reduce performance, especially at high resolution.

The launcher's ON checkbox enables or disables the pack file. The active shader is selected in the shader mod's in-game menu, such as the Iris or Oculus shader selection. The launcher cannot verify which shader is active inside the game.

If the shader pack does not appear in that menu, check that the shader mod is installed and enabled, that the pack is enabled in VoidLauncher, and that the archive has the expected `shaders/` or `shaderpack.mcmeta` structure.

### Update and remove shader packs

**Check for updates** works for shader packs. An update replaces the pack file; restart the game or reload the shader mod if the old file remains in use. **Remove** permanently deletes the selected pack from the instance.

## Choosing the right content type

| Goal | Install |
|---|---|
| Add blocks, items, mechanics, UI, performance changes or other code | A **mod** that matches the Minecraft version and loader |
| Change textures, models, sounds, language files or other assets | A **resource pack** |
| Change lighting, shadows, water, sky or other rendering | A **shader pack**, plus a compatible shader mod |

If you are new to modding, start with one content type at a time. Install the loader-compatible mod first, confirm that the game still starts, and then add resource packs or shaders.

## Common problems

| Problem | What to do |
|---|---|
| No compatible version is found in the catalog | Try another catalog, another project version, or install a local file built for the instance's Minecraft version and loader. |
| A catalog does not load | Check the internet connection and select **Retry**. Try the other catalog if the problem continues. |
| A mod does not appear or the game crashes after installing it | Check that the mod matches the loader and Minecraft version, that it is enabled, and that its required dependencies are installed. Check **Terminal → Game Logs**. |
| A resource pack does not appear | Check that `pack.mcmeta` is at the archive root, that the pack is enabled, and that its priority is correct. Press F3 + T or restart. |
| A shader pack does not appear | Install and enable a compatible shader mod, enable the pack in VoidLauncher, and select it in the shader mod's in-game menu. |
| An update fails | Close Minecraft, check the internet connection and free disk space, then run the update check again. |
| Removed content cannot be restored | Catalog content can be downloaded again. For a local file, restore it from your own copy or from an instance backup. |

## Related guides

- [Instances and Mod Loaders](instances-and-loaders.md)
- [Installation and first launch](installation.md)
- [VoidLauncher overview](overview.md)
- [User Guide](../README.md)
- [Documentation index](../../README.md)
