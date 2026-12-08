# VoidLauncher Overview

**English** | [Русский](../ru/overview.md)

[← User Guide](../README.md) · [Documentation index](../../README.md)

VoidLauncher is an independent, open-source desktop launcher for **Minecraft: Java Edition** on Windows. It installs and starts the game, prepares Java, keeps each build isolated, and brings versions, mod loaders, accounts, content and maintenance tools into one application.

> VoidLauncher is not a Minecraft server, not a Bedrock Edition launcher, and not affiliated with Mojang Studios or Microsoft. Minecraft is a trademark of Mojang Studios.

## What VoidLauncher is for

A regular Minecraft installation keeps game files, mods and settings in one place. VoidLauncher separates them: every instance has its own Minecraft version, mod loader, Java configuration, content and settings, so changing one build does not affect another.

The launcher handles the preparation around the game:

- downloads the files for the selected Minecraft version;
- installs Fabric, Forge or NeoForge when you choose a modded instance;
- finds or downloads a compatible Java runtime;
- starts the game with the memory, JVM arguments and resolution of the selected instance;
- keeps worlds, mods, resource packs, shader packs, servers and screenshots with that instance.

VoidLauncher does not include Minecraft itself. Game files are downloaded from Mojang's services for the version you select, and you need an account to launch the game.

## What you can do with it

### Create and launch instances

An instance is an isolated Minecraft build. You can create instances with different versions and loaders, give each one its own name, icon, banner and notes, and launch them independently. The launcher remembers the last played instance and tracks playtime.

Instances can be duplicated, renamed, exported, backed up and restored. Backups and exports are useful before changing a large modpack or moving a build to another computer.

### Install mod loaders

VoidLauncher supports these mod loaders:

- **Vanilla** — the unmodified game;
- **Fabric**;
- **Forge**;
- **NeoForge**.

Loader versions are requested from the respective official services. A loader may not offer a build for every Minecraft version; in that case the launcher shows the versions that are actually available, and you can choose another loader or Minecraft version.

### Manage mods, resource packs and shader packs

You can browse and install mods, resource packs and shader packs from Modrinth (CurseForge is temporarily unavailable while official API access is being arranged), or import local files. Installed content can be enabled, disabled or removed per instance. Resource packs have a configurable priority order.

For mods, the launcher can check for updates and review compatibility before installing or updating. The installed mod list of an instance can also be exported.

### Install and update modpacks

VoidLauncher can browse and install modpacks from Modrinth and ATLauncher. CurseForge is temporarily unavailable while official API access is being arranged. It can also import `.mrpack` and ZIP modpack archives. Each installed modpack becomes a separate instance with its own loader and Minecraft version.

Supported modpacks can be updated and repaired. Updating a modpack does not mix its files with another instance.

### Use accounts

VoidLauncher works with three kinds of accounts:

- **Microsoft** — the licensed Minecraft account. Microsoft accounts can manage their skin and cape from the launcher.
- **Ely.by** — an account on the Ely.by service. Its skin is changed on the official Ely.by website; the launcher provides a direct link.
- **Offline** — a local username that does not authenticate with Mojang. Online-mode servers may reject offline accounts.

You can keep several accounts, switch the active account and sign out of saved accounts.

### Maintain and troubleshoot

The launcher includes tools for keeping a build healthy:

- **Verify Files** checks game, loader and content files;
- **Repair** restores supported launcher-managed problems;
- backups and restore for instances and worlds;
- per-instance worlds, a server list with status checks, and screenshots;
- a **Terminal** page with the live game console and launcher logs;
- **Diagnostics** for checking the system, network and a selected instance;
- an in-app bug report that collects diagnostics and redacts sensitive values.

### Keep the launcher updated

VoidLauncher checks for updates published through GitHub Releases after startup. When an update is available, it offers **Update Now** or **Later**. You can also check manually in **Settings → About → Check for updates**.

## Key concepts

| Term | Meaning |
|---|---|
| **Instance** | An isolated Minecraft build with its own version, loader, Java settings, content, worlds and configuration. |
| **Mod loader** | The layer that loads mods: Vanilla, Fabric, Forge or NeoForge. |
| **Account** | The identity used to launch the game: Microsoft, Ely.by or offline. |
| **Managed Java** | A Java runtime downloaded and verified by VoidLauncher when no suitable system runtime is available. |
| **Data directory** | The folder where VoidLauncher stores instances, downloads, configuration, logs and accounts. |

### Instances

Instances are the main unit of the launcher. A new instance is created from a Minecraft version and, optionally, a mod loader version. The launcher downloads the version files and prepares the loader. From that point on, the instance keeps its own mods, resource packs, shader packs, worlds, servers, screenshots and settings.

This isolation is the reason VoidLauncher can keep several modpacks and test builds on one computer without merging their files.

### Accounts

A Microsoft account is the normal choice for licensed Minecraft: Java Edition play. Ely.by is a separate account service, and an offline account is a local name that does not prove ownership of Minecraft. The active account is marked in the Accounts page; if you add several accounts, select the one you want and choose **Make active**.

### Java

Minecraft: Java Edition runs on Java, and different Minecraft versions require different Java versions. VoidLauncher detects installed 64-bit Java runtimes and selects a compatible one. If no suitable runtime is found, the launcher can download and verify a managed runtime before launch.

You do not have to install Java before using the launcher. If you prefer to use your own runtime, set its path in **Settings → Java & performance → Java Path**.

### Data directory

By default, VoidLauncher stores its data in `%APPDATA%\VoidLauncher`. This is separate from the program folder: the NSIS installer normally places the application in `%LOCALAPPDATA%\VoidLauncher`, while the MSI package uses `C:\Program Files\VoidLauncher`.

**Settings → General → Data Directory** shows the actual path and provides an **Open data folder** button. The current Settings interface does not include a control to move the data directory.

## Supported Minecraft edition

VoidLauncher supports **Minecraft: Java Edition only**. It works with release versions and snapshots published by Mojang.

**Bedrock Edition is not supported.** A Bedrock integration plan exists in the [roadmap index](../../roadmaps/README.md), but it is a plan for future work, not a feature of the current launcher.

Linux and macOS are not supported.

## Supported operating systems

VoidLauncher runs on **Windows 10 and Windows 11, 64-bit**. 32-bit Windows is not supported.

The launcher uses the Microsoft Edge WebView2 Runtime to render its interface. WebView2 is usually already present on Windows 10 and Windows 11; if it is missing, the installer can download it. An internet connection is required for that download, for game and Java downloads, for online catalogs, for account sign-in and for launcher updates.

The amount of free disk space depends on the Minecraft version, mods, modpacks and resource packs you install. The launcher does not publish one fixed size for all configurations.

## Main components and technologies

| Layer | Role |
|---|---|
| **Tauri 2 and WebView2** | The desktop shell that hosts the launcher window. |
| **Rust backend** | Instance files, downloads, loader installation, Java preparation, launching and Windows integration. |
| **React and TypeScript** | The user interface and the workflows for instances, accounts, content and settings. |
| **Vite** | The frontend build tool. |
| **Tokio** | The asynchronous runtime used by the native backend for network and file work. |
| **Mojang services** | Minecraft version metadata, game files and assets. |
| **Loader services** | Fabric, Forge and NeoForge version metadata and installer files. |
| **Modrinth, CurseForge and ATLauncher** | Modrinth provides mod, resource pack, shader pack and modpack catalogs; ATLauncher provides modpacks. CurseForge is temporarily unavailable while official API access is being arranged. |
| **Microsoft and Ely.by** | Account authentication. |
| **GitHub Releases** | Launcher releases and update metadata. |
| **Tailscale** | The private network used by the experimental Rooms feature. |

The source code is available on [GitHub](https://github.com/veb898-cyber/VoidLauncher) under the MIT License. VoidLauncher is an independent project and is not endorsed by Mojang Studios or Microsoft.

## Experimental features

### Rooms (multiplayer over Tailscale)

Rooms is network play between two launchers over a private Tailscale network. It is **disabled by default** and must be enabled in **Settings → Experimental**. After it is enabled, the sidebar shows a **Multiplayer** tab.

> **Experimental:** Rooms has not yet been validated on two real devices. It may change between releases, fail to find a host or disconnect. It requires Tailscale to be installed and signed in; the launcher does not store Tailscale passwords.

The regular **Servers** tab inside an instance is separate from Rooms. It is a normal server list with status checks and does not require Tailscale.

## Where to get help

- [Installation and first launch](installation.md) — install the launcher, add an account, create a build and start the game.
- [User Guide](../README.md) — the entry page for all user guides.
- [Documentation index](../../README.md) — user, technical, roadmap and development documentation.
- [GitHub Issues](https://github.com/veb898-cyber/VoidLauncher/issues) — bug reports, feature requests and questions.
- **Settings → About → Report a bug** — opens the in-app report form. It can collect diagnostics and redacts tokens, passwords, session IDs and private paths, but review the report before submitting it.
- [Security policy](../../../SECURITY.md) — how to report a vulnerability privately. Do not post security issues publicly.

## Next steps

- [Install VoidLauncher and start the game for the first time](installation.md)
- [Read the project README](../../../README.md)
- [Browse the documentation index](../../README.md)
