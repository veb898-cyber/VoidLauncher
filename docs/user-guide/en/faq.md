# Frequently Asked Questions

**English** | [Русский](../ru/faq.md)

[← User Guide](../README.md) · [Documentation index](../../README.md)

Short answers to common practical questions. Follow the linked guide when you need the full procedure.

## Is VoidLauncher free, and is it affiliated with Mojang?

VoidLauncher is free and open source under the MIT License. It is an independent project and is not affiliated with Mojang Studios or Microsoft.

Download it only from the official [GitHub Releases](https://github.com/veb898-cyber/VoidLauncher/releases/latest) page. Third-party builds and repacks are not supported.

## Which systems are supported?

Windows 10 or Windows 11, 64-bit. Linux, macOS, 32-bit Windows and Bedrock Edition are not supported.

The launcher also needs the Microsoft Edge WebView2 Runtime. Windows normally includes it; the installer can download it when it is missing. See [Installation and first launch](installation.md).

## Which mod loaders are supported?

Vanilla (no mod loader), Fabric, Forge and NeoForge. Each instance uses one loader (or none) and one Minecraft version.

Quilt is not supported. A modpack that requires Quilt is rejected during import or installation instead of being installed as a broken pack. See [Instances and Mod Loaders](instances-and-loaders.md).

## Does VoidLauncher update itself?

Yes. The launcher checks for updates shortly after startup and offers to download and install them. You can also check manually in **Settings → About → Check for updates**.

If the in-app update cannot complete, use the official installer from the Releases page. See [Troubleshooting](troubleshooting.md).

## Do I need to install Java?

A 64-bit Java runtime is required to run Minecraft, but you do not have to install one in advance. VoidLauncher can download and manage a compatible runtime for the instance.

Managed Java can be updated to a newer maintenance release of the same major before launch. This is enabled by default in **Settings → Java & performance**. A custom Java path is never modified. You can also select an existing 64-bit Java installation globally or per instance. See [Java problems](troubleshooting.md#java-problems).

## Do I need a Microsoft account?

No. VoidLauncher supports Microsoft, Ely.by and offline accounts, and one account must be active to launch the game.

An offline account works in singleplayer and on servers that allow offline mode. Official online-mode servers require a Microsoft account that owns Minecraft: Java Edition. See [Accounts](accounts.md).

## Is Microsoft sign-in safe?

Yes. The launcher uses the Microsoft device-code flow: you open the Microsoft page in a browser and enter the displayed code there. Your Microsoft password is entered on Microsoft's page, not in VoidLauncher.

Access tokens are stored in Windows Credential Manager. **Sign out** removes the local account entry and its saved sign-in. Never share a device code or token with anyone.

## Can I use more than one account?

Yes. Add as many Microsoft, Ely.by and offline accounts as you need. Only one account is active at a time, and only the active account is used to launch the game. If no account is active, choose **Make active**; the launcher does not select one automatically.

Select the account and choose **Make active** to switch. See [Accounts](accounts.md).

## What is the difference between an instance and a modpack?

An instance is an isolated setup with its own Minecraft version, loader, Java path, memory, content and settings. A modpack is a pack manifest that installs a prepared set of mods, configs and overrides.

Installing a pack creates a new instance. Update tracking is stored for catalog-installed Modrinth and CurseForge packs. See [Modpacks](modpacks.md).

## Where are instances, mods and worlds stored?

The data directory is `%APPDATA%\VoidLauncher`. Instances live in `%APPDATA%\VoidLauncher\instances\<name>`, and each instance keeps its game files, mods, configs and worlds in its `.minecraft` folder.

Launcher logs are in `%APPDATA%\VoidLauncher\logs`, and game logs are in `%APPDATA%\VoidLauncher\logs\game`. **Settings → General → Data Directory** shows the actual path and provides **Open data folder**.

## Can I import a modpack from CurseForge, Prism or MultiMC?

Modrinth, CurseForge/FTB, Prism/MultiMC and ATLauncher archives can be imported with **Import**.

An import always creates a new instance. Local imports are not tracked as modpacks, so the **Modpack** dialog, its update action and **Restore Missing** are not available for them. See [Modpacks](modpacks.md).

## Does Verify Files or Repair fix mods?

No. **Verify Files** checks mods, resource packs and shader packs but never modifies them. **Repair** restores launcher-managed game, loader, library, asset and Java files only.

For a tracked modpack, use **Restore Missing** to restore absent pack files. For a corrupt user file that still exists, replace it manually. See [Verify, Repair and Backups](verify-repair-backups.md).

## Are backups created automatically?

No. Create an instance backup from the instance context menu, or a world backup from the **Worlds** tab.

Backups are stored inside the instance. Deleting the instance also deletes its backups, so copy important archives elsewhere. See [Verify, Repair and Backups](verify-repair-backups.md).

## How do I get help or report a bug?

Start with [Troubleshooting](troubleshooting.md), then check **Terminal → Launcher Logs** and **Terminal → Game Logs**. **Settings → Diagnostics → Run Diagnostics** checks the system and the selected instance.

To report a bug, open **Settings → About → Report a bug**, review the redacted report and submit it through GitHub. Report security vulnerabilities through [SECURITY.md](../../../SECURITY.md), not a public issue.

## Related guides

- [Overview](overview.md)
- [Installation and first launch](installation.md)
- [Instances and Mod Loaders](instances-and-loaders.md)
- [Mods, Resource Packs and Shader Packs](mods-resourcepacks-shaders.md)
- [Modpacks](modpacks.md)
- [Accounts](accounts.md)
- [Verify, Repair and Backups](verify-repair-backups.md)
- [Troubleshooting](troubleshooting.md)
- [User Guide](../README.md)
- [Documentation index](../../README.md)
