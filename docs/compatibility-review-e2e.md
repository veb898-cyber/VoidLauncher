# Compatibility Review E2E

Checked-in Windows UI tests for the ContentManager update flow, the
Pre-update Compatibility Review, and the startup splash lifecycle.

## Technology

The suite drives the **real Tauri application and its real WebView2 UI** over the
WebView2 remote-debugging protocol (CDP). It uses Node 24's built-in `fetch` and
`WebSocket`, so no Playwright/Chromium download or external automation runtime is
required.

Why this fits VoidLauncher:

- the tests exercise the production React UI, Tauri commands and Rust analyzer;
- WebView2 is the runtime the application already uses;
- CDP works on the Windows GitHub Actions runner and locally without installing
  another browser;
- screenshots, DOM state and computed styles are available for diagnostics;
- there is no mock of the analyzer or of the install transaction.

The tests do **not** replace the analyzer with a success fixture. Candidate JARs
are built as real Fabric JARs and parsed by the production metadata parser; the
review comes from the real analyzer. Only the external provider transport is
replaced by a controlled loopback fixture server.

## Isolation

A test-only Cargo feature `e2e` is used by the E2E binary. It is **not enabled in
production builds** and only provides:

- `VOIDLAUNCHER_E2E_DATA_DIR` as the application data/config root (instances,
  logs and auth files stay in the temporary directory);
- `VOIDLAUNCHER_E2E_MUTEX` as a unique single-instance mutex, so tests do not
  collide with the user's launcher or with each other;
- `VOIDLAUNCHER_E2E_MODRINTH_API` as the provider base URL;
- `VOIDLAUNCHER_E2E_WEBVIEW_DIR` as the per-scenario WebView2 user-data folder;
- a loopback `http://127.0.0.1` download origin and shortened retry backoff for
  controlled fault scenarios.

The E2E build compiles with an empty Tauri window list. `lib.rs` then creates
the main window through the Tauri/WebView2 API and passes
`--remote-debugging-port=0` plus the isolated data directory directly to
WebView2. This matters on elevated Windows processes (the GitHub Actions
runner): WebView2 150+ ignores `WEBVIEW2_*` argument overrides there, so the
environment-variable route alone would expose no CDP endpoint. WebView2 writes
the chosen port to `EBWebView/DevToolsActivePort`, which the harness reads.

E2E builds use a no-op credential store, so the Windows Credential Manager is
never read or written. The automatic GitHub updater check and the
installer-language registry lookup are also short-circuited in E2E. No real
account, game installation, instance or provider API is used.

Each scenario gets:

- a fresh temporary data directory;
- a fresh WebView2 user-data directory;
- its own fixture provider HTTP server and OS-assigned WebView2 debugging port;
- generated test JARs and sidecar metadata;
- cleanup in `finally`, with `taskkill /T` for the app process tree.

The local user configuration and instances are never read or modified.

## Fixtures and provider

`e2e/lib/fixtures.mjs` builds real ZIP/JAR files with `fflate`:
`fabric.mod.json`, declared dependencies/breaks and nested JAR mod entries for
the duplicate-ID scenario. The same helper writes the instance JSON and
`.index/*.voidlauncher.json` sidecars.

`e2e/lib/provider.mjs` is a loopback Modrinth-compatible origin:

- `POST /v2/version_files/update` maps installed SHA-1 hashes to fixture versions;
- `GET /v2/version/{id}` and project endpoints feed candidate metadata;
- `GET /files/{name}` serves the generated JARs.

No test depends on real Modrinth or CurseForge availability.

## Scenarios

`e2e/compatibility-review.test.mjs`:

| Scenario | Coverage |
|---|---|
| A | compatible update: review, old/new versions, apply, JAR replacement, sidecar, no staging files |
| B | confirmed conflict: blocked Update, override, apply through the reviewed batch |
| C | Update All: one review for both mods, dependency between updated mods, both replacements |
| C2 | partial Update All: one success, one checksum failure, old failed mod preserved, partial toast |
| D | stale snapshot: external JAR added after review, batch stops, old and external files preserved, error visible |
| E | six duplicate-ID groups: aggregate collapsed, unique affected mods, nested technical details, roles/versions, no raw IDs |
| F | unresolved dependency: neutral wording, no invented missing mod, override policy preserved |
| G1 | checksum failure: old JAR/sidecar remain, no new JAR, no staging |
| G2 | sidecar publication failure: rollback restores old JAR and byte-identical sidecar |

The suite also verifies that the duplicate headline preview is hidden while the
aggregate is expanded, and that technical details remain hidden until the second
disclosure is opened.

`e2e/startup-splash.test.mjs` reloads the real application with an instrumented
document and verifies that the splash exists from the first document, stays for
at least the short intro, disappears before the readiness timeout, and leaves
the mounted UI without a splash overlay. It repeats the cycle with a normal
theme and with Liquid Glass and checks the theme-specific splash colours.

## Local run

From the repository root:

```powershell
npm install
npm run test:e2e
```

This builds `dist/`, builds the debug Tauri binary through `e2e/build.mjs`
(with the `e2e` and `custom-protocol` features plus the empty-window config),
and runs both Node test files sequentially.

To rerun after the binary is already built:

```powershell
npm run test:e2e:only
```

The harness verifies that the executable was produced by `e2e/build.mjs` (it
contains the `e2e` feature and the API debugging configuration) and fails with
a clear message if another `cargo build`/`cargo test` overwrote it. Run
`npm run test:e2e:build` again in that case.

Node 24 or newer is required. The real launcher may stay open: E2E uses a
separate data directory, WebView2 profile and single-instance mutex.

## CI

`.github/workflows/e2e.yml` runs on Windows for pull requests to `main` that
touch the frontend, `src-tauri/`, `e2e/`, build config, package files, docs or
the workflow. It:

1. installs Node/Rust and caches Cargo;
2. verifies the WebView2 runtime is present;
3. builds the E2E application;
4. runs the Node E2E suite;
5. uploads `e2e-artifacts/` on failure.

The standard `CI` workflow remains responsible for unit, integration and
frontend component tests.

## Diagnostics

On failure the harness writes to `e2e-artifacts/<scenario>/` where applicable:

- `failure.png` — WebView2 screenshot when the app reached the UI;
- `launcher.log` — application log from the isolated data directory;
- `process.log` — child stdout/stderr when the app was launched;
- `launch.log` — launch/stop diagnostics when CDP never became reachable or the
  app process did not exit;
- `processes.txt` — WebView2/launcher process list captured after a launch or
  stop failure;
- `provider.log` — provider requests made by the application.

Success runs for scenario E also write `E1-collapsed.png`,
`E2-collapsed-technical.png` and `E3-technical.png` for visual review.

## Limitations

- Windows/WebView2 only; no Linux/macOS E2E runtime is implemented.
- The splash test verifies the DOM lifecycle inside WebView2. The native
  window-reveal and first-frame background are verified manually against the
  built production executable, because CDP cannot observe the OS window before
  the page target exists.
- The fixture provider replaces the external HTTP layer, not the analyzer,
  resolver, gate or transactional install.
- Checksum failures retry through the production downloader, but the E2E build
  shortens the retry backoff so a failure scenario does not add minutes to CI.
- The UI suite covers sidecar-publication rollback (G2). Backend-only failure
  modes such as a blocked content restore or import-staging rollback are covered
  by Rust integration tests; reproducing arbitrary filesystem failures through
  the real UI would require invasive fault injection and is intentionally not
  added.
- The suite asserts observable UI/DOM state and real files on disk. It is not a
  pixel-diff visual regression suite.
