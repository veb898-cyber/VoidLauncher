# Installing and Starting VoidLauncher

**English** | [Русский](../ru/installation.md)

[← User Guide](../README.md) · [Documentation index](../../README.md)

This guide covers the Windows installer, the first launch, account setup and the first Minecraft instance. It describes the current launcher interface; the version number in installer file names changes with each release.

## Before you install

### System requirements

| Requirement | Why it is needed | Notes |
|---|---|---|
| **Windows 10 or Windows 11, 64-bit** | Supported operating system | 32-bit Windows, Linux and macOS are not supported. |
| **Microsoft Edge WebView2 Runtime** | Renders the launcher interface | Usually already installed on Windows 10/11. The installer can download it when it is missing. |
| **64-bit Java** | Runs Minecraft | VoidLauncher can download and verify a managed runtime. An existing 64-bit Java installation is optional. |
| **Internet connection** | Downloads, account sign-in, catalogs and updates | The installer needs it only when WebView2 must be downloaded. Creating and launching an instance also downloads files. |
| **Free disk space** | Game files, assets, mods and modpacks | The required size depends on the Minecraft version and content. |
| **An account** | Identifies you to Minecraft | Microsoft, Ely.by or offline. An offline account works locally, but online-mode servers may reject it. |

The hard platform requirements are Windows 10/11 x64 and WebView2. Java does not have to be installed in advance: if no suitable 64-bit runtime is found, the launcher downloads a managed one. You can use an offline account instead of a Microsoft or Ely.by account, but an account of some kind is needed to launch the game.

RAM, CPU and GPU requirements depend on the Minecraft version, mods and modpacks. VoidLauncher selects a default memory allocation based on the installed RAM, and you can change it later in **Settings → Java & performance**.

Tailscale is not part of the normal installation. It is required only for the experimental Rooms feature.

## Download VoidLauncher

1. Open the [latest VoidLauncher release](https://github.com/veb898-cyber/VoidLauncher/releases/latest).
2. In the **Assets** section, download the installer for your computer.
3. Do not download the launcher from third-party sites or file mirrors.

The release contains these installers:

| Asset | What it is | When to use it |
|---|---|---|
| `VoidLauncher_<version>_x64-setup.exe` | NSIS installer | Recommended for most users. |
| `VoidLauncher_<version>_x64_en-US.msi` | MSI package | For an all-user installation or managed deployment. Requires administrator rights. |

The `<version>` part changes with every release. Use the newest release unless you have a specific reason to install an older build.

## Choose an installer

| | NSIS `.exe` | MSI `.msi` |
|---|---|---|
| **Install scope** | Current Windows user | All users of the computer |
| **Administrator rights** | Normally not required | Required |
| **Default program folder** | `%LOCALAPPDATA%\VoidLauncher` | `C:\Program Files\VoidLauncher` |
| **Installer language** | English or Russian dialog | English wizard only |
| **Shortcuts** | Start menu; desktop shortcut optional on the finish page | Start menu and desktop shortcuts |
| **Best for** | Most users | Managed or all-user installations |

**Recommendation:** use the NSIS `.exe` installer for a normal personal installation. It installs for the current user and normally does not ask for administrator rights. Installing WebView2 may still ask for permission separately.

Choose one installer type and stay with it. If you want to switch from one type to the other, uninstall the existing version first so that two installations do not compete.

## Install with the NSIS installer

1. Run `VoidLauncher_<version>_x64-setup.exe`.
2. If Windows SmartScreen appears, check that the file came from the official Releases page before continuing. The typical problems section below explains the warning.
3. In the first dialog, choose the installer language: **English** or **Russian**. This choice is remembered and used for the launcher's first start.
4. On the welcome page, select **Next**.
5. Choose the installation folder. The default is `%LOCALAPPDATA%\VoidLauncher`. You can select another local folder, then choose **Next**.
6. Select **Install** and wait for the files to be copied. If WebView2 is missing, the installer downloads and installs it during this step.
7. On the finish page, you can leave **Create desktop shortcut** selected and choose whether to start VoidLauncher immediately. A Start menu shortcut is created automatically.

If the installer detects an older VoidLauncher installation, it may first offer to uninstall or reinstall the existing version. Follow the wizard to finish that step before installing the new version.

### WebView2 during installation

WebView2 is the Microsoft component that displays the launcher interface. Windows 10 and Windows 11 normally include it. If it is missing, the NSIS installer downloads the Microsoft WebView2 bootstrapper and runs it.

This step requires an internet connection and may ask for permission to install the runtime. If the download is blocked by a proxy, VPN, firewall or antivirus, install WebView2 manually from [Microsoft's WebView2 page](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) and run the VoidLauncher installer again.

## Install with the MSI package

1. Run `VoidLauncher_<version>_x64_en-US.msi`.
2. Windows asks for administrator permission because the MSI installs for all users. Confirm the prompt if you want to continue.
3. The MSI wizard is in English. Select **Next** on the welcome page.
4. Choose the installation folder. The default is `C:\Program Files\VoidLauncher`. Select **Next**.
5. Select **Install** and wait. If WebView2 is missing, the MSI also downloads and installs it.
6. Select **Finish**. Start menu and desktop shortcuts are created.

The MSI does not offer the NSIS language dialog. On a first MSI installation the launcher starts in English; you can change the interface language later in **Settings → Appearance → Language**.

The MSI is a per-machine package. If a newer version is already installed, Windows Installer may refuse to install an older package with the message **“A newer version of VoidLauncher is already installed.”** Uninstall the newer version first, or install the newer package instead.

## First launch

1. Start VoidLauncher from the Start menu, the desktop shortcut or the finish page of the installer.
2. The launcher opens on **Home**. The sidebar contains **Home**, **Instances**, **Accounts**, **Terminal** and **Settings**. A **Multiplayer** tab appears only after the experimental Rooms feature is enabled.
3. If the NSIS installer language was Russian, the interface starts in Russian. If no language was stored (for example, after a fresh MSI installation), it starts in English. To change it, open **Settings → Appearance → Language**. The change applies immediately.
4. If no account is connected, Home shows **Sign in to play Minecraft** and the main button says **LOG IN**. Select it to open the Accounts page.

The main button on Home changes with your state: **LOG IN** when no active account is connected, **CREATE** when an active account exists but there is no instance yet, and **PLAY** when an active account and at least one instance exist.

### Sign in with Microsoft

Use the Microsoft account that owns Minecraft: Java Edition.

1. Open **Accounts**.
2. Select **Add Microsoft**.
3. In the Sign In dialog, select **Sign in with Microsoft**.
4. A short device code appears. Select the code to copy it if needed, then select **Open Microsoft Login**.
5. Enter the code on the Microsoft page and complete the sign-in.
6. Return to VoidLauncher. The dialog shows **Waiting for authorization...** until the account is added.

The code is temporary. Do not share it with anyone. If it expires or the browser is closed, close the dialog and start again.

### Add an Ely.by account

1. Open **Accounts**.
2. Select **Add Ely.by**.
3. Enter your **Ely.by Username or Email** and **Password**.
4. Confirm to add the account.

Ely.by is a separate account service, not a Mojang account. Its skin is changed on the official Ely.by website; the launcher provides a link from the account card.

### Add an offline account

1. Open **Accounts**.
2. Select **Add Offline**.
3. Enter a **Username**. It must be 3–16 characters long and contain only Latin letters, digits and underscores. Cyrillic characters are not allowed.
4. Select **Add**.

Offline accounts are local and do not authenticate with Mojang. They can be used to launch the game locally, but online-mode servers may reject them.

### Choose the active account

The account used for launching is marked **ACTIVE**. If you have several accounts, select the one you want and choose **Make active**.

## Create your first instance

1. Open **Instances**.
2. Select the **+** button in the instance list header.
3. In the **Create Instance** dialog, keep the **New** tab selected.
4. Enter an **Instance Name**.
5. Choose a **Minecraft Version**. Use the search field if needed, and switch between **Releases**, **Snapshots** and **All**.
6. Choose a **Mod Loader**: **Vanilla**, **Fabric**, **Forge** or **NeoForge**. For a modded loader, select a loader version from the list.
7. Select **Create Instance** and wait while the launcher downloads the version files and prepares the loader.

The dialog also has **Modpacks** and **Import** tabs for modpack-based builds; this guide uses the **New** tab for the first instance.

If the Minecraft version list fails to load, check the internet connection and select **Retry**. If a loader is not available for the selected Minecraft version, choose another loader or another Minecraft version. The launcher only shows loader versions that the selected service actually offers.

If creation is interrupted, the instance may remain in the list with **Setup incomplete**. Open the instance's context menu and choose **Finish Setup**. **Verify Files** can show what is still missing.

## Launch the game for the first time

1. Open **Home**.
2. Select **PLAY** on the instance card, or select the main **PLAY** button. You can also open **Instances**, right-click the instance and choose **Play**.
3. If no suitable Java runtime is installed, the launcher opens **Preparing Java** and downloads a managed 64-bit runtime. Wait for the download to finish.
4. The launcher downloads any missing game files, assets or libraries.
5. Minecraft starts.

The instance details page does not have a separate Play button.

The first launch can take several minutes because the launcher may need to download Java, assets and libraries. Later launches usually start faster because the files are already present.

An explicit active account is required to launch. If Home shows **LOG IN**, add an account on the **Accounts** page and choose **Make active**.

The launcher can minimize or close itself after a successful game launch, depending on **Settings → General → Action after game launch**.

## Initial settings worth checking

| Settings section | What to check |
|---|---|
| **General** | The data directory path, **Open data folder**, game logs, **Clear Cache**, the action after game launch, notification preferences, the **FreeType vulnerability notifications** toggle and the independent mod compatibility checks for installing and updating. |
| **Java & performance** | **Memory Allocation**, the default GC preset, **Java Path**, **Update Java before launch**, detected Java installations and managed Java downloads. |
| **Appearance** | Language, theme, interface font and optional reduction of visual effects. Language changes apply immediately. |
| **Network** | Proxy settings if your network requires a proxy for downloads, sign-in or updates. |
| **Experimental** | Rooms is off by default. Leave it off unless you are testing the experimental feature. |
| **Diagnostics** | **Run Diagnostics** checks the system, network and a selected instance without changing files. |
| **About** | **Check for updates**, the installed version and **Report a bug**. |

Most settings that change the launcher configuration are saved with **Save Changes**. Language and appearance preferences apply immediately; proxy settings take effect immediately and are reverted if you leave without saving.

**FreeType vulnerability notifications** are in **General → Notifications**. Turning them off hides only the user-facing vulnerability warning and its help action. The security check keeps running, and file-integrity warnings remain visible.

## Where files are stored

| What | Default location |
|---|---|
| Program files installed by NSIS | `%LOCALAPPDATA%\VoidLauncher` |
| Program files installed by MSI | `C:\Program Files\VoidLauncher` |
| User data, configuration and instances | `%APPDATA%\VoidLauncher` |
| Instances | `%APPDATA%\VoidLauncher\instances` |
| Launcher log | `%APPDATA%\VoidLauncher\logs\launcher.log` |
| Game logs | `%APPDATA%\VoidLauncher\logs\game` |

The NSIS program folder and the user data folder have the same last name, but they are different directories. Do not delete the data folder unless you intend to remove your instances, downloads, settings and accounts.

**Settings → General → Data Directory** shows the actual data directory and provides **Open data folder**. The current Settings interface does not include a control to move the data directory.

## Update or uninstall

### Updates

VoidLauncher checks for updates after startup. When an update is available, the **Update Available** dialog offers **Update Now** or **Later**. To check manually, open **Settings → About → Check for updates**.

Updates are downloaded from GitHub Releases. The launcher verifies the update signature before installing it and then restarts.

### Uninstall

1. Open Windows **Settings → Apps → Installed apps** (Windows 11) or **Apps & features** (Windows 10).
2. Find **VoidLauncher** and choose **Uninstall**.
3. Follow the uninstaller.

Uninstalling the program does not necessarily remove the user data directory. Back up any instances or worlds you want to keep before uninstalling. If you want to remove the data as well, open the data directory from **Settings → General** first and check its contents.

## Typical problems

### Windows SmartScreen blocks the installer

Windows may show **“Windows protected your PC”** or an **Unknown publisher** warning. VoidLauncher uses its own update signature, but the installer is not signed with a commercial Windows code-signing certificate, so SmartScreen can warn about it.

Check that the file came from the official [VoidLauncher Releases](https://github.com/veb898-cyber/VoidLauncher/releases/latest) page. If you trust the source, open **More info** and choose **Run anyway**. If you are not sure where the file came from, do not run it.

### The installer cannot install WebView2

The installation may stop while downloading or installing WebView2 when the network blocks Microsoft's download servers.

1. Check the internet connection and any proxy, VPN or firewall.
2. Install WebView2 manually from [Microsoft's WebView2 page](https://developer.microsoft.com/en-us/microsoft-edge/webview2/).
3. Run the VoidLauncher installer again.

If WebView2 is already installed, the installer skips this step.

### The app opens a blank window or does not start

A blank window usually means WebView2 is missing, damaged or blocked.

1. Install or repair WebView2 from [Microsoft's WebView2 page](https://developer.microsoft.com/en-us/microsoft-edge/webview2/).
2. Make sure you are using 64-bit Windows 10 or Windows 11.
3. Check whether another VoidLauncher window is already open; only one copy can run at a time.
4. If the problem continues, reinstall VoidLauncher with the same installer type. Your data directory is not removed by reinstalling.

### The MSI refuses to install an older version

If Windows Installer reports **“A newer version of VoidLauncher is already installed,”** the MSI is trying to downgrade an existing installation. Uninstall the newer version first, or install the newer package instead.

### VoidLauncher says it is already running

VoidLauncher allows only one running copy. Close the existing window from the taskbar or Task Manager, then start the launcher again.

### The Minecraft version or loader list does not load

These lists come from Mojang and the loader services, so a temporary network problem can interrupt them.

1. Check the internet connection and proxy settings.
2. Select **Retry** in the Create Instance dialog.
3. If a loader is not available for the selected Minecraft version, choose another loader or another Minecraft version.

### Java setup fails

The launcher needs a 64-bit Java runtime. If the automatic download fails:

1. Check the internet connection and free disk space.
2. Install a 64-bit Java runtime, for example [Adoptium Temurin](https://adoptium.net/).
3. In VoidLauncher, open **Settings → Java & performance → Java Path** and select the Java executable.
4. Try launching the instance again.

If Java setup still fails, run **Settings → Diagnostics → Run Diagnostics** and include the launcher log in a bug report.

### The game does not start

1. If the instance shows **Setup incomplete**, open its context menu and choose **Finish Setup**.
2. Open the instance context menu and choose **Verify Files**, then use **Repair** if the check finds repairable problems.
3. Open **Terminal → Game Logs** and **Terminal → Launcher Logs** to see the last error.
4. If the problem appeared after adding mods, test a Vanilla instance or disable the most recent mods.
5. Run **Settings → Diagnostics → Run Diagnostics**.
6. If the problem continues, use **Settings → About → Report a bug** and review the generated report before submitting it.

### Microsoft sign-in does not complete

1. Check the internet connection and make sure the Windows date and time are correct.
2. Make sure you are using the Microsoft account that owns Minecraft: Java Edition.
3. If the device code has expired, close the dialog and start the sign-in again.
4. If you use a proxy, check **Settings → Network** and try again.

## Next steps

- [VoidLauncher overview](overview.md)
- [User Guide](../README.md)
- [Documentation index](../../README.md)
- [Project README](../../../README.md)
- [GitHub Issues](https://github.com/veb898-cyber/VoidLauncher/issues)
- [Security policy](../../../SECURITY.md)
