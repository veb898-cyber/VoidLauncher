# VoidLauncher

**VoidLauncher — Open-Source Minecraft: Java Edition Launcher for Windows.**

**English** | [Русский](README.ru.md)

[Latest release](https://github.com/veb898-cyber/VoidLauncher/releases/latest) · [All releases](https://github.com/veb898-cyber/VoidLauncher/releases) · [Issues](https://github.com/veb898-cyber/VoidLauncher/issues) · [Documentation](docs/README.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)

VoidLauncher is an independent, open-source desktop launcher for Minecraft: Java Edition on Windows 10/11 x64. It keeps Minecraft versions, modded instances, accounts and content in one place while each instance remains isolated with its own game version, mod loader, Java configuration, content and settings.

## About

VoidLauncher handles the setup around Minecraft: installing game files and mod loaders, preparing Java, launching the game, and keeping separate instances separate. It is intended for players who want one desktop application for several modded and unmodded setups without sharing files or settings between them.

VoidLauncher is not a Minecraft server, not a Bedrock Edition launcher, and not a replacement for the official Minecraft account system. It works with the accounts and services described below.

## Features

### Instances and launch

- Create isolated instances with their own Minecraft version, mod loader, Java path, memory and GC settings, JVM arguments, resolution, icon, banner and notes.
- Choose release or snapshot versions published by Mojang and install Vanilla, Fabric, Forge or NeoForge for the selected version.
- Launch instances independently. The launcher tracks playtime and the last played instance.
- Duplicate, rename, export, back up and restore instances without mixing their files or settings.

### Mods, resource packs and shader packs

- Browse and install mods, resource packs and shader packs from Modrinth; CurseForge is temporarily unavailable while official API access is being arranged.
- Import local content, enable or disable mods and resource packs, remove content, and set resource-pack priority.
- Check for mod updates and review mod compatibility before installing or updating mods.
- Export the installed mod list of an instance.

### Modpacks

- Browse and install modpacks from Modrinth and ATLauncher; CurseForge is temporarily unavailable while official API access is being arranged.
- Import `.mrpack` and ZIP modpack archives.
- Update and repair supported Modrinth modpacks while keeping their instance content separate. CurseForge pack updates and restores are paused until access is arranged.
- Each installed modpack becomes an isolated instance with its own loader and Minecraft version.

### Accounts

- Add Microsoft, Ely.by and offline accounts, switch the active account, and sign out of saved accounts.
- Microsoft accounts can manage their skin and cape from the launcher.
- Ely.by skins are managed on the official Ely.by website; the launcher provides a direct link.
- Offline accounts use a local username and do not authenticate with Mojang.

### Maintenance and tools

- Verify game, loader and content files with **Verify Files**; **Repair** restores supported launcher-managed files but never replaces user mods, resource packs or shader packs.
- Back up and restore instances and worlds, and export an instance for safekeeping.
- Manage worlds, a server list with status checks, and screenshots for each instance.
- Track playtime per instance.
- Download a compatible managed Java runtime when a suitable system runtime is not available.

### Launcher updates

VoidLauncher checks for launcher updates published through GitHub Releases and can download and install an available update.

### Language

The launcher interface is available in English and Russian. The NSIS installer also offers both languages.

## Supported Minecraft versions and mod loaders

VoidLauncher supports **Minecraft: Java Edition** only. Release and snapshot versions come from Mojang's version metadata.

The available mod loaders are:

- **Vanilla**
- **Fabric**
- **Forge**
- **NeoForge**

Loader versions are fetched from the respective official services. A loader may not be available for every Minecraft version, and the launcher shows the versions that the selected loader actually offers.

Bedrock Edition, Linux and macOS are not supported.

## System requirements

- **Windows 10 or Windows 11, x64.**
- **WebView2 Runtime.** Windows 10/11 normally includes it; the installer can download it if it is missing.
- **A compatible 64-bit Java runtime.** VoidLauncher can download a managed Java runtime when needed.
- **Internet access** for the installer when WebView2 is missing, the first game download, online catalogs, account sign-in, Java downloads and launcher updates.
- Enough free disk space for the selected game version, assets, mods and modpacks; the exact size depends on the content.

The recommended NSIS `.exe` installer installs for the current Windows user and normally does not require administrator rights. An MSI package is also published; its installer behavior can differ.

## Installation and first launch

1. Open [GitHub Releases](https://github.com/veb898-cyber/VoidLauncher/releases/latest) and download the latest release.
2. Run the NSIS setup executable (`*-setup.exe`). It installs for the current user and normally does not require administrator rights. An MSI package is also available; do not assume that the MSI and NSIS installers behave identically.
3. Start VoidLauncher and add or select an account on the Accounts page.
4. Create an instance, choose a Minecraft version and a mod loader, and wait for the launcher to prepare the required files.
5. Press **Play**. Missing game files and managed Java are downloaded when needed.

You can view the data directory location and open it from Settings → General. Java path, memory settings, proxy and other launcher preferences can be changed in Settings. If game or loader files are missing or damaged, open the instance menu and use **Verify Files** and **Repair**.

## Limitations and notes

- VoidLauncher is a Windows application for Minecraft: Java Edition. It does not support Bedrock Edition, Linux or macOS.
- Not every mod, resource pack, shader pack, modpack or loader version is compatible with every Minecraft version. Check the project or pack page before installing.
- Modrinth, ATLauncher, Mojang services and network availability can affect browsing, downloads, account sign-in and updates. CurseForge integration is temporarily unavailable while official API access is being arranged.
- Offline accounts are local accounts and do not authenticate with Mojang. Online-mode servers may reject them.
- The MSI installer may have different privileges or installation behavior from the recommended NSIS installer.
- Feature availability can vary between launcher releases. Use the latest release for the current feature set.
- **Rooms is experimental.** See the section below before enabling it.

## Experimental: Rooms

Rooms is network play over Tailscale. It is disabled by default and must be enabled in **Settings → Experimental**. Rooms has not yet been validated on two real devices, may change between releases, and may fail to connect. It requires Tailscale to be installed and signed in; the launcher does not store Tailscale passwords.

The regular **Servers** tab is separate from Rooms and does not require Tailscale.

## Documentation

This README is the main overview of the product and its user-facing workflows. Additional project documentation, technical notes and implementation plans are collected in the [documentation index](docs/README.md). For task-based help, see the [User Guide](docs/user-guide/README.md). For contribution setup, architecture and test commands, see [CONTRIBUTING.md](CONTRIBUTING.md).

## Development and technology

### Requirements

- Windows 10/11 x64
- Node.js 24 or newer
- Rust stable
- [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)
- WebView2

### Commands

```bash
npm install
npm run tauri dev
npm run tauri build
```

`npm run tauri build` produces the application and Windows installers. See [CONTRIBUTING.md](CONTRIBUTING.md#tests-and-checks) for the full test and pull-request checklist.

### Technology

VoidLauncher is built with [Tauri](https://tauri.app/), Rust, React, TypeScript, Vite and Tokio. The native backend handles instance files, downloads, loader installation, launching and Windows integration; the React interface handles the user workflows.

## Support and contributing

- Use [GitHub Issues](https://github.com/veb898-cyber/VoidLauncher/issues) for bugs, feature requests and questions. For a new bug, use the [bug report form](https://github.com/veb898-cyber/VoidLauncher/issues/new?template=bug_report.yml); for a feature, use the [feature request form](https://github.com/veb898-cyber/VoidLauncher/issues/new?template=feature_request.yml).
- The in-app **Settings → About → Report a bug** flow collects diagnostics, redacts sensitive values, and opens the bug report form with the fields filled in. Review the report before submitting it.
- Do not report security vulnerabilities in a public issue. Follow [SECURITY.md](SECURITY.md) and use GitHub's private vulnerability reporting.
- Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request, and follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## License and independence

VoidLauncher is released under the [MIT License](LICENSE). Special third-party notices, including the authlib-injector exception, are documented in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). Other dependencies remain under their respective licenses.

VoidLauncher is an independent project. It is not affiliated with, endorsed by, or sponsored by Mojang Studios or Microsoft. Minecraft is a trademark of Mojang Studios.
