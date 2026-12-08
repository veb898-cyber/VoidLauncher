# Troubleshooting

**English** | [Русский](../ru/troubleshooting.md)

[← User Guide](../README.md) · [Documentation index](../../README.md)

This guide helps you diagnose common problems without deleting data unnecessarily. Start with the tools below, then use the section that matches the symptom.

> **Do not delete instance folders, shared `libraries`, `assets` or `versions` folders, accounts or configuration files as a first step.** These folders are used by multiple instances. Prefer verification, repair and backups.

## Diagnostic tools and logs

| Tool | Where to find it | What it provides |
|---|---|---|
| **Terminal** | Sidebar → **Terminal** | The live game console and launcher logs. |
| **Game Logs** | **Terminal → Game Logs** | Launches, crash analysis, crash reports and the latest game output. |
| **Launcher Logs** | **Terminal → Launcher Logs** | Launcher activity, download and launch errors. |
| **Diagnostics** | **Settings → Diagnostics → Run Diagnostics** | System, network, disk, Java and selected-instance checks. It does not change files. |
| **Bug report** | **Settings → About → Report a bug** | Collects diagnostics and logs for a GitHub issue, with redaction of tokens, passwords, session IDs and private paths. |
| **File Verification** | Instance context menu → **Verify Files** | Checks and repairs supported launcher-managed files. See [Verify, Repair and Backups](verify-repair-backups.md). |

Default log locations:

- launcher log: `%APPDATA%\VoidLauncher\logs\launcher.log`;
- game logs: `%APPDATA%\VoidLauncher\logs\game`.

The in-app report is safer than manually copying a log because it redacts known sensitive values. Review the generated report before submitting it; never paste passwords, tokens or account secrets into a public issue.

## The launcher does not start

- **Symptoms:** double-clicking does nothing; a window flashes and closes; Windows says the app is already running; the installer completes but the app never opens.
- **Possible causes:** WebView2 is missing or broken; the system is not 64-bit Windows 10/11; another copy is already running; the installation is incomplete; security software blocks the executable.
- **What to check:** confirm Windows 10/11 x64; look for an existing VoidLauncher window or process; check the Microsoft WebView2 Runtime; reinstall with the same installer type. Reinstalling does not remove the data directory.
- **VoidLauncher tools:** run the same installer type again; install or repair WebView2; use the [Installation and first launch](installation.md) steps.
- **Logs:** check `%APPDATA%\VoidLauncher\logs\launcher.log` and `panic.log` in the same data directory if they exist.
- **When to report:** if it still does not start after WebView2 repair and reinstall, open a GitHub issue with the Windows version, installer type, exact error and the available log or panic file.

## WebView2 errors or a blank window

- **Symptoms:** a blank or white window; an error about WebView2; the interface never appears; the window opens but does not respond.
- **Possible causes:** the Microsoft Edge WebView2 Runtime is missing, damaged or blocked; the installer could not download it; a proxy, firewall or antivirus blocks it.
- **What to check:** install or repair WebView2 from Microsoft's official WebView2 page; check internet access if the installer must download it; run the installer again.
- **VoidLauncher tools:** use the installer's WebView2 step or install WebView2 manually; then start the launcher.
- **Logs:** launcher log and the installer error.
- **When to report:** if WebView2 is confirmed installed and working but VoidLauncher still shows a blank window, include the WebView2 version and launcher log.

## Java problems

- **Symptoms:** **Setting up Java** fails; **Java is missing or unusable**; the game exits immediately; the launcher reports a Java version or architecture problem.
- **Possible causes:** no compatible 64-bit Java; the configured Java path is missing or points to an unusable runtime; the required Java download failed because of network, disk or permissions; the selected Java does not match the Minecraft version.
- **What to check:** open **Settings → Java & performance** and review detected Java installations, the Java path, available disk space and the network. For a per-instance path, open **Instance Settings → Java Path**.
- **VoidLauncher tools:** download a managed Java runtime; clear an invalid custom path to return to auto-detection; run **Verify Files** and **Repair** for a missing required runtime; run Diagnostics.
- **Logs:** **Terminal → Launcher Logs** and **Terminal → Game Logs**; the Java setup dialog shows the failing stage.
- **When to report:** if a 64-bit Java installation is detected and selected but launch still fails, include the Java version, path (not a token), Minecraft version, launcher log and the exact error.

## Minecraft does not start

- **Symptoms:** pressing Play does nothing; the launcher reports a launch failure; the game window closes immediately; **main class not found** or **game already running**.
- **Possible causes:** no active account; incomplete instance setup; unusable Java; missing or corrupt game, loader or asset files; a mod crash; insufficient memory or disk space; a locked file; another game process is already running.
- **What to check:** confirm an active account; check for **Setup incomplete**; review instance memory and Java; free disk space; close an existing Minecraft process; test without recently added mods.
- **VoidLauncher tools:** **Finish Setup**, **Verify Files** and **Repair**, **Terminal → Game Logs**, **Crash Analysis**, **Diagnostics** and the instance backup.
- **Logs:** **Terminal → Game Logs** and **Terminal → Launcher Logs**; open the crash report from Crash Analysis when one exists.
- **When to report:** if a clean instance with supported Java and repaired files still fails, include the instance version/loader, Java version, launcher log, game log and crash report.

## Mod loader installation fails

- **Symptoms:** **Installing Fabric/Forge/NeoForge loader...** ends with an error; the instance remains **Setup incomplete**; the loader version list is unavailable.
- **Possible causes:** the loader service or network is unavailable; the selected loader version does not exist for the Minecraft version; Java or loader processor files are unavailable; disk space or permissions are insufficient; an unsupported loader is required.
- **What to check:** confirm the loader and Minecraft version; retry the loader list; check internet, proxy, disk and Java; try another loader version.
- **VoidLauncher tools:** **Retry** in the relevant dialog, **Finish Setup**, **Verify Files** and **Repair**, or change the loader version. VoidLauncher supports Vanilla, Fabric, Forge and NeoForge; a pack that requires Quilt is not supported.
- **Logs:** **Terminal → Launcher Logs** and the loader installation error.
- **When to report:** if the loader service is reachable and a supported loader still fails, include Minecraft version, loader, loader version, Java version and launcher log.

## Downloads fail or stop

- **Symptoms:** installation stops; files remain missing; **Network unavailable**, **Access denied** or **Not enough disk space**; a partial import report.
- **Possible causes:** network or proxy failure; provider outage; insufficient disk space; a file locked by antivirus or another process; a failed checksum or interrupted download.
- **What to check:** test the connection and proxy in **Settings → Network**; free disk space; close programs that may lock the instance; retry the download.
- **VoidLauncher tools:** **Retry download**, **Pause/Resume** during a catalog modpack install, **Verify Files** and **Repair** for corrupted launcher files. **Clear Cache** frees shared assets and libraries, but they are downloaded again; it does not remove instances, worlds or mods.
- **Logs:** **Terminal → Launcher Logs**; the partial import report lists failing files.
- **When to report:** if a specific file or provider repeatedly fails after network and disk checks, include the file name, source, error and launcher log.

## Modrinth, CurseForge or ATLauncher catalog errors

- **Symptoms:** the catalog does not load; search fails; results are empty; **No compatible version found**; installation from the catalog fails.
- **Possible causes:** network or proxy failure; temporary provider outage or rate limit; filters that exclude the project; no version for the selected Minecraft version and loader.
- **What to check:** confirm the internet connection and proxy; retry the search; clear filters; check the project's supported Minecraft versions and loader; try the other catalog.
- **VoidLauncher tools:** **Retry**, another catalog tab, or local import of a file you already have. CurseForge integration is temporarily unavailable while official API access is being arranged; Modrinth and ATLauncher remain available.
- **Logs:** **Terminal → Launcher Logs** and the catalog error message.
- **When to report:** if a specific project consistently fails while other projects work, include the project URL or ID, the exact error and the launcher log. Do not include account secrets.

### CurseForge shows a temporary unavailability message

This is expected while official API access is being arranged. Modrinth and ATLauncher remain available. Installed CurseForge mods and packs stay on disk and can still be launched; catalog installs, updates and CurseForge pack imports are paused until access is restored.

## A mod or modpack does not install

- **Symptoms:** install button does not start; a duplicate-name error; dependency or conflict warning; the pack remains incomplete; the game crashes after installation.
- **Possible causes:** empty or duplicate instance name; wrong Minecraft version or loader; missing dependency; declared mod conflict; unsupported pack format; pack target version differs from the instance; partial download.
- **What to check:** use a unique instance name; confirm the loader and Minecraft version; review the compatibility report and dependencies; check the import format; read the partial install report.
- **VoidLauncher tools:** change a mod version, **Resolve conflicts**, **Retry download**, **Restore Missing** for a tracked pack, **Verify Files** and **Repair**, or create a new instance for a pack targeting another version.
- **Logs:** **Terminal → Launcher Logs** and **Terminal → Game Logs** after a failed launch.
- **When to report:** if the same supported pack or mod fails with the correct loader/version and repaired files, include the project, version, loader, error and logs.

## Account sign-in fails

- **Symptoms:** Microsoft code is rejected; **Waiting for authorization...** ends with an error; **SIGN-IN REQUIRED**; Ely.by credentials fail; offline username is rejected.
- **Possible causes:** expired or denied device code; no internet or proxy problem; Microsoft account does not own Minecraft: Java Edition; saved session is missing or no longer refreshable; incorrect Ely.by credentials; invalid offline username.
- **What to check:** check internet, proxy and Windows date/time; use the account that owns Java Edition; re-enter Ely.by credentials; review the offline rules (3–16 Latin letters, digits or underscores).
- **VoidLauncher tools:** open **Accounts** and follow [Accounts](accounts.md): **Add Microsoft**, **Add Ely.by**, **Add Offline**, or **Make active**.
- **Logs:** the account dialog error and **Terminal → Launcher Logs**. Never share a device code, password or token.
- **When to report:** if a valid Microsoft or Ely.by account still fails after retry, include the service, exact error and launcher log; redact personal data.

## Missing or corrupt files

- **Symptoms:** verification reports missing or corrupt files; the game reports missing libraries, assets, client JAR or loader files; Minecraft crashes during startup.
- **Possible causes:** interrupted download; file deleted or changed outside the launcher; disk error; antivirus action; a mod or pack file damaged independently of the launcher.
- **What to check:** run **Verify Files**, first **Quick** and then **Deep**; review whether the issue is in launcher files or user content; check the disk.
- **VoidLauncher tools:** **Repair** for launcher-managed files; **Restore Missing** for missing tracked-modpack files; restore an instance or world backup for user data. User content is never repaired automatically.
- **Logs:** **Terminal → Launcher Logs**, **Terminal → Game Logs** and the verification report.
- **When to report:** if Repair repeatedly fails for the same launcher-managed files, include the verification report and launcher log. Do not delete shared `libraries`, `assets` or `versions` folders.

## Not enough disk space

- **Symptoms:** **Not enough disk space**; downloads, extraction, repair or backup fail; the game closes while loading.
- **Possible causes:** a large modpack or world; accumulated backups; shared assets and libraries; insufficient free space on the drive that holds the data directory.
- **What to check:** run **Settings → Diagnostics** and review free space; check the data directory and instance sizes; identify obsolete backups or instances.
- **VoidLauncher tools:** **Settings → General → Storage and cache → Clear Cache** removes shared assets and libraries but not instances, worlds, mods or settings; they are downloaded again. Remove unused content or old backups only after confirming you have another copy.
- **Logs:** launcher log and the exact disk error.
- **When to report:** if Diagnostics shows enough free space but downloads still fail, include the drive, free space, data directory location and launcher log.

## Mod conflicts and incompatible versions

- **Symptoms:** the game crashes on startup; missing classes or mixin errors; a mod does not appear; the compatibility review reports conflicts; a mod works alone but not with others.
- **Possible causes:** a mod for another loader or Minecraft version; missing dependency; duplicate mod identity; a declared incompatibility; an outdated loader; changes after a loader or pack update.
- **What to check:** confirm the loader and Minecraft version of every mod; review the pre-install compatibility review and installed-content badges; check the latest game log and Crash Analysis.
- **VoidLauncher tools:** disable recently added mods (the checkbox in the content list keeps the file), use **Crash Analysis → Disable mod** when it identifies a culprit, **Verify Files** to check launcher files, and a backup before large changes. **Repair** does not change user mods.
- **Logs:** **Terminal → Game Logs**, **Crash Analysis**, and the crash report.
- **When to report:** if the conflict persists with compatible versions and repaired files, include the mod list or exported mod list, loader, Minecraft version and crash report.

## Launcher update fails

- **Symptoms:** **Update Check Failed**; download stops; installation fails; **Use proxy only** error.
- **Possible causes:** network or proxy failure; GitHub unavailable; proxy-only mode configured without a reachable proxy; insufficient disk space or permissions.
- **What to check:** check **Settings → Network**; retry; confirm the proxy works; free disk space; download the latest installer from the official Releases page if the in-app update cannot complete.
- **VoidLauncher tools:** **Settings → About → Check for updates**, the updater retry, or a manual installer from the official release. Do not download installers from third-party mirrors.
- **Logs:** **Terminal → Launcher Logs** and the updater error.
- **When to report:** if the official installer downloads but update installation fails, include the error, installer type and launcher log.

## The game closes unexpectedly

- **Symptoms:** the Minecraft window disappears; a crash report appears; the game returns to the launcher; **Crash Analysis** reports a mod, driver or memory problem.
- **Possible causes:** a mod or mixin crash; incompatible mod versions; insufficient Java memory; a graphics driver problem; corrupt game files; a native crash.
- **What to check:** open **Terminal → Game Logs**, select the latest run and use **Crash Analysis**; read the crash report; check the driver suggestion; confirm the instance is fully prepared.
- **VoidLauncher tools:** **Crash Analysis**, **Disable mod** (close the game first; the file is renamed to `.disabled` and can be enabled again), **Open driver site**, **Check files**, **Verify Files** and **Repair**, and the instance backup.
- **Logs:** game log, crash report and launcher log.
- **When to report:** if the crash repeats without a clear culprit, include the crash report, game log, mod list, Java version and instance version/loader.

## When to create a bug report

Create a report when the problem remains after the safe checks above, especially if it repeats with a supported configuration.

1. Run **Settings → Diagnostics → Run Diagnostics** and note the detected problems.
2. Reproduce the problem once and note the exact steps, expected result and actual result.
3. Open **Settings → About → Report a bug**.
4. Select the relevant instance and run diagnostics if the form offers it.
5. Review the redacted report; remove anything private that remains.
6. Submit the report through GitHub Issues.

Do not include passwords, tokens, device codes, session identifiers or private file contents. For security vulnerabilities, follow [SECURITY.md](../../../SECURITY.md) instead of opening a public issue.

If VoidLauncher cannot start, open a GitHub issue with the Windows version, installer type, WebView2 status and any available launcher or panic log.

## Related guides

- [Installation and first launch](installation.md)
- [Verify, Repair and Backups](verify-repair-backups.md)
- [Instances and Mod Loaders](instances-and-loaders.md)
- [Mods, Resource Packs and Shader Packs](mods-resourcepacks-shaders.md)
- [Modpacks](modpacks.md)
- [Accounts](accounts.md)
- [User Guide](../README.md)
- [Documentation index](../../README.md)
