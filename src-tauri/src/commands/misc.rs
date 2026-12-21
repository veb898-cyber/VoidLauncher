// ==================== Misc Commands ====================
// File operations, launch state, cache clearing,
// system info, and configuration commands.

use crate::config::AppConfig;
use crate::events;
use crate::AppState;
use tauri::{AppHandle, Manager, Runtime, State, Webview};

/// Metadata shape expected by the JS `Update` class from
/// `@tauri-apps/plugin-updater`.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterCheckMetadata {
    pub rid: tauri::ResourceId,
    pub current_version: String,
    pub version: String,
    pub body: Option<String>,
    pub raw_json: serde_json::Value,
}

/// Check for an update using exactly the requested connection policy.
///
/// E2E builds must not depend on GitHub availability or open an update modal
/// in the middle of a scenario.
#[cfg(feature = "e2e")]
#[tauri::command]
pub async fn cmd_updater_check<R: Runtime>(
    _webview: Webview<R>,
    _mode: String,
) -> Result<Option<UpdaterCheckMetadata>, String> {
    Ok(None)
}

/// The plugin's JS API only exposes a proxy URL and cannot force a direct
/// connection, so the renderer calls this command instead of the plugin's
/// `check` for both attempts. It uses the plugin's public `UpdaterExt` API and
/// returns the same metadata/resource the plugin's own command would; the
/// returned `Update` still performs the plugin's normal signature and
/// installer validation.
#[cfg(not(feature = "e2e"))]
#[tauri::command]
pub async fn cmd_updater_check<R: Runtime>(
    webview: Webview<R>,
    mode: String,
) -> Result<Option<UpdaterCheckMetadata>, String> {
    use tauri_plugin_updater::UpdaterExt;

    // The renderer only chooses between the allowed attempt types; the
    // backend still enforces the master switch and strict mode so a direct
    // request cannot slip through even if the renderer asks for one.
    let proxy_enabled = crate::download::proxy_enabled();
    let proxy_only = crate::download::proxy_only_enabled();
    let effective_mode = resolve_updater_mode(proxy_enabled, proxy_only, &mode)?;

    let mut builder = webview.updater_builder();
    match effective_mode {
        "direct" => {
            if proxy_enabled && proxy_only {
                return Err("Proxy-only mode forbids a direct updater request".to_string());
            }
            builder = builder.no_proxy();
        }
        "proxy" => {
            let url = crate::download::proxy_client_url()
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Updater proxy is not configured or usable".to_string())?;
            let parsed =
                reqwest::Url::parse(&url).map_err(|e| format!("Invalid updater proxy URL: {e}"))?;
            builder = builder.proxy(parsed);
        }
        other => return Err(format!("Unknown updater mode: {other}")),
    }

    let updater = builder.build().map_err(|e| e.to_string())?;
    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Ok(None);
    };

    let metadata = UpdaterCheckMetadata {
        rid: 0,
        current_version: update.current_version.clone(),
        version: update.version.clone(),
        body: update.body.clone(),
        raw_json: update.raw_json.clone(),
    };
    let rid = webview.resources_table().add(update);
    Ok(Some(UpdaterCheckMetadata { rid, ..metadata }))
}

/// Resolve the attempt type the updater is allowed to use. Kept separate from
/// the webview command so the parent/child proxy rules can be unit-tested:
/// a disabled master switch always means direct, and strict mode rejects any
/// direct attempt even if the renderer asks for one.
#[cfg(any(test, not(feature = "e2e")))]
fn resolve_updater_mode(
    proxy_enabled: bool,
    proxy_only: bool,
    requested: &str,
) -> Result<&str, String> {
    if !proxy_enabled {
        return Ok("direct");
    }
    match requested {
        "proxy" => Ok("proxy"),
        "direct" if proxy_only => {
            Err("Proxy-only mode forbids a direct updater request".to_string())
        }
        "direct" => Ok("direct"),
        other => Err(format!("Unknown updater mode: {other}")),
    }
}

#[cfg(test)]
mod updater_mode_tests {
    use super::resolve_updater_mode;

    #[test]
    fn master_switch_off_forces_direct_even_with_proxy_only_saved() {
        assert_eq!(
            resolve_updater_mode(false, true, "proxy").unwrap(),
            "direct"
        );
        assert_eq!(
            resolve_updater_mode(false, false, "proxy").unwrap(),
            "direct"
        );
    }

    #[test]
    fn strict_mode_rejects_direct_but_allows_proxy() {
        assert!(resolve_updater_mode(true, true, "direct").is_err());
        assert_eq!(resolve_updater_mode(true, true, "proxy").unwrap(), "proxy");
    }

    #[test]
    fn fallback_mode_allows_both_attempts() {
        assert_eq!(
            resolve_updater_mode(true, false, "direct").unwrap(),
            "direct"
        );
        assert_eq!(resolve_updater_mode(true, false, "proxy").unwrap(), "proxy");
    }

    #[test]
    fn unknown_modes_are_rejected() {
        assert!(resolve_updater_mode(true, false, "bogus").is_err());
    }
}

#[tauri::command]
pub async fn cmd_rename_file(
    state: State<'_, AppState>,
    from: String,
    to: String,
) -> Result<(), String> {
    let config = state.config.lock().map_err(|e| e.to_string())?;
    let instances_dir = config.instances_dir();
    let from_path = std::path::Path::new(&from);
    let to_path = std::path::Path::new(&to);
    // Open the source first to fail fast on missing/unreadable files.
    let _ = std::fs::File::open(from_path).map_err(|e| e.to_string())?;
    let from_canon = from_path
        .canonicalize()
        .map_err(|_| "Access denied: invalid source path".to_string())?;
    let base_canon = instances_dir
        .canonicalize()
        .map_err(|_| "Invalid base".to_string())?;
    if !from_canon.starts_with(&base_canon) {
        return Err("Access denied: path is outside instances directory".to_string());
    }
    // Target may not exist yet; check parent
    if let Some(parent) = to_path.parent() {
        let parent_canon = parent
            .canonicalize()
            .map_err(|_| "Access denied: invalid target path".to_string())?;
        if !parent_canon.starts_with(&base_canon) {
            return Err("Access denied: target is outside instances directory".to_string());
        }
    }
    std::fs::rename(&from, &to).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_delete_file(state: State<'_, AppState>, path: String) -> Result<(), String> {
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        let canon = std::path::Path::new(&path)
            .canonicalize()
            .map_err(|_| "Access denied: invalid path".to_string())?;
        let base_canon = instances_dir
            .canonicalize()
            .map_err(|_| "Invalid base".to_string())?;
        if !canon.starts_with(&base_canon) {
            return Err("Access denied: path is outside instances directory".to_string());
        }
        std::fs::remove_file(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Read an image file picked via the OS file dialog so the renderer never
/// needs a broad filesystem scope. Restricted to image extensions and a
/// size limit — an XSS in the renderer cannot exfiltrate arbitrary files.
#[tauri::command]
pub async fn cmd_read_image_file(path: String) -> Result<Vec<u8>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
        // Canonicalize first: resolves symlinks and rejects non-existent paths,
        // so the extension check below cannot be bypassed by aliasing.
        let file = std::path::Path::new(&path)
            .canonicalize()
            .map_err(|_| "Invalid file path".to_string())?;
        if !file.is_file() {
            return Err("Not a file".to_string());
        }
        let ext = file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if !["png", "jpg", "jpeg", "ico"].contains(&ext.as_str()) {
            return Err("File must be a PNG, JPG or ICO image".to_string());
        }
        let meta = std::fs::metadata(&file).map_err(|e| e.to_string())?;
        if meta.len() > MAX_IMAGE_BYTES {
            return Err("Image file is too large (max 10 MB)".to_string());
        }
        std::fs::read(&file).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Reject URL text that can make a hand-written authority parser disagree
/// with the WHATWG parser. Backslashes are normalised to `/` by `url` and
/// control characters are stripped/ignored by some URL consumers, so both are
/// refused before the URL reaches `Url::parse`.
fn reject_ambiguous_url_text(raw: &str) -> Result<(), String> {
    if raw
        .chars()
        .any(|character| character == '\\' || character.is_control())
    {
        return Err("URL contains characters that can change host parsing".to_string());
    }
    Ok(())
}

/// Validate the parsed URL used by the page-asset fetcher. The caller must
/// obtain the hostname and port from this same `Url` object for DNS validation
/// and IP pinning — never from a second hand-written parse.
fn validate_page_asset_url_object(url: &reqwest::Url) -> Result<(), String> {
    if url.scheme() != "https" {
        return Err("Only https URLs are allowed".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URL must not contain a username or password".to_string());
    }
    if url.host_str().is_none() {
        return Err("URL has no host".to_string());
    }
    // An explicit :443 is equivalent to no port; every other port is refused
    // so an allowlisted/public hostname cannot address an unrelated service.
    if url.port().is_some_and(|port| port != 443) {
        return Err("Only the standard HTTPS port 443 is allowed".to_string());
    }
    Ok(())
}

fn validate_page_asset_url(raw: &str) -> Result<reqwest::Url, String> {
    // Check the raw input, not the trimmed form: a control character at
    // either edge is still an ambiguous URL source.
    reject_ambiguous_url_text(raw)?;
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("URL is empty".to_string());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| "Invalid URL".to_string())?;
    validate_page_asset_url_object(&url)?;
    Ok(url)
}

/// Hostname (or IP literal) from the already validated URL, with IPv6
/// brackets removed. This exact string is used for DNS resolution and for
/// reqwest's `resolve()` pinning.
fn page_asset_host(url: &reqwest::Url) -> Result<String, String> {
    let host = url
        .host_str()
        .ok_or_else(|| "URL has no host".to_string())?;
    let host = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host);
    if host.is_empty() {
        return Err("URL has no host".to_string());
    }
    Ok(host.to_string())
}

/// Match an IPv4 address against a CIDR prefix using bit operations.
fn ipv4_in(v4: &std::net::Ipv4Addr, network: [u8; 4], prefix: u8) -> bool {
    debug_assert!(prefix <= 32);
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(prefix))
    };
    let network = u32::from(std::net::Ipv4Addr::new(
        network[0], network[1], network[2], network[3],
    ));
    (u32::from(*v4) & mask) == (network & mask)
}

/// Match an IPv6 address against a CIDR prefix using bit operations.
fn ipv6_in(v6: &std::net::Ipv6Addr, network: [u16; 8], prefix: u8) -> bool {
    debug_assert!(prefix <= 128);
    let mask = if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - u32::from(prefix))
    };
    let network = u128::from(std::net::Ipv6Addr::new(
        network[0], network[1], network[2], network[3], network[4], network[5], network[6],
        network[7],
    ));
    (u128::from(*v6) & mask) == (network & mask)
}

/// Extract the IPv4 address embedded in the well-known NAT64 prefix
/// `64:ff9b::/96`. Other IPv4/IPv6 translation prefixes have a different or
/// variable layout and are handled conservatively below.
fn nat64_well_known_ipv4(v6: &std::net::Ipv6Addr) -> Option<std::net::Ipv4Addr> {
    if !ipv6_in(v6, [0x0064, 0xff9b, 0, 0, 0, 0, 0, 0], 96) {
        return None;
    }
    let octets = v6.octets();
    Some(std::net::Ipv4Addr::new(
        octets[12], octets[13], octets[14], octets[15],
    ))
}

/// Special-purpose IPv6 ranges that must not be treated as ordinary public
/// destinations. IPv4-mapped and IPv4-compatible (including NAT64's embedded
/// IPv4) are handled in [`is_public_ip`] before this predicate so their
/// embedded address is judged by IPv4 rules.
///
/// Policy notes:
/// - `2001::/23` is blocked as a whole. IANA marks its broad entry
///   Destination=False/Globally-Reachable=False unless a more specific
///   allocation applies. The specific globally reachable entries are protocol
///   anycast (PCP/TURN/DNS-SD), AMT, AS112, ORCHIDv2 and DETs — not ordinary
///   HTTPS content hosts — so allowing them would only widen the SSRF surface.
///   Teredo (`2001::/32`) and benchmarking (`2001:2::/48`) are inside this
///   block; documentation (`2001:db8::/32`) is a separate prefix and is
///   blocked explicitly below.
/// - `2002::/16` (6to4) is refused as a whole. It is a deprecated relay
///   mechanism, the registry does not mark it globally reachable, and
///   accepting it would require trusting relay behavior for embedded IPv4.
/// - `2620:4f:8000::/48` (AS112) is globally reachable special-purpose space
///   inside the `2620::/23` allocation and is not blocked.
/// - `64:ff9b::/96` is decoded and its IPv4 is checked with the IPv4 policy.
///   Every other address in the enclosing `64:ff9b::/32` translation space is
///   refused: `64:ff9b:1::/48` is local-use with no single embedded-IPv4
///   position, and the remaining subprefixes are not ordinary global unicast.
fn is_v6_reserved(v6: &std::net::Ipv6Addr) -> bool {
    ipv6_in(v6, [0x0064, 0xff9b, 0, 0, 0, 0, 0, 0], 32) // translation space
        || ipv6_in(v6, [0x0100, 0, 0, 0, 0, 0, 0, 0], 64) // 100::/64 discard-only
        || ipv6_in(v6, [0x0100, 0, 0, 1, 0, 0, 0, 0], 64) // 100:0:0:1::/64 dummy
        || ipv6_in(v6, [0x2001, 0, 0, 0, 0, 0, 0, 0], 23) // IETF protocol assignments
        || ipv6_in(v6, [0x2001, 0x0db8, 0, 0, 0, 0, 0, 0], 32) // documentation
        || ipv6_in(v6, [0x2002, 0, 0, 0, 0, 0, 0, 0], 16) // 6to4 (deprecated relay)
        || ipv6_in(v6, [0x3fff, 0, 0, 0, 0, 0, 0, 0], 20) // documentation
        || ipv6_in(v6, [0x5f00, 0, 0, 0, 0, 0, 0, 0], 16) // SRv6 SIDs
}

/// IANA IPv6 Global Unicast Address Space allocations with status `ALLOCATED`.
///
/// Source: <https://www.iana.org/assignments/ipv6-unicast-address-assignments/>
/// Registry last updated: 2025-10-10.
///
/// The table lists blocks allocated to the RIRs and IETF/IANA. It does not mean
/// that every individual address inside a block is assigned to an end host,
/// routable or safe. This list is used only to reject address space that IANA
/// has not allocated and keeps reserved for future allocation.
///
/// Update this list only after re-checking the CSV:
/// <https://www.iana.org/assignments/ipv6-unicast-address-assignments/ipv6-unicast-address-assignments.csv>
/// Include rows with `Status = ALLOCATED` only; `RESERVED` rows must stay out.
/// The special-purpose denylist in [`is_v6_reserved`] still applies on top.
const IANA_ALLOCATED_GLOBAL_UNICAST_V6: &[([u16; 8], u8)] = &[
    // 2001::/16
    ([0x2001, 0x0000, 0, 0, 0, 0, 0, 0], 23), // 2001::/23
    ([0x2001, 0x0200, 0, 0, 0, 0, 0, 0], 23), // 2001:200::/23
    ([0x2001, 0x0400, 0, 0, 0, 0, 0, 0], 23), // 2001:400::/23
    ([0x2001, 0x0600, 0, 0, 0, 0, 0, 0], 23), // 2001:600::/23
    ([0x2001, 0x0800, 0, 0, 0, 0, 0, 0], 22), // 2001:800::/22
    ([0x2001, 0x0c00, 0, 0, 0, 0, 0, 0], 23), // 2001:c00::/23
    ([0x2001, 0x0e00, 0, 0, 0, 0, 0, 0], 23), // 2001:e00::/23
    ([0x2001, 0x1200, 0, 0, 0, 0, 0, 0], 23), // 2001:1200::/23
    ([0x2001, 0x1400, 0, 0, 0, 0, 0, 0], 22), // 2001:1400::/22
    ([0x2001, 0x1800, 0, 0, 0, 0, 0, 0], 23), // 2001:1800::/23
    ([0x2001, 0x1a00, 0, 0, 0, 0, 0, 0], 23), // 2001:1a00::/23
    ([0x2001, 0x1c00, 0, 0, 0, 0, 0, 0], 22), // 2001:1c00::/22
    ([0x2001, 0x2000, 0, 0, 0, 0, 0, 0], 19), // 2001:2000::/19
    ([0x2001, 0x4000, 0, 0, 0, 0, 0, 0], 23), // 2001:4000::/23
    ([0x2001, 0x4200, 0, 0, 0, 0, 0, 0], 23), // 2001:4200::/23
    ([0x2001, 0x4400, 0, 0, 0, 0, 0, 0], 23), // 2001:4400::/23
    ([0x2001, 0x4600, 0, 0, 0, 0, 0, 0], 23), // 2001:4600::/23
    ([0x2001, 0x4800, 0, 0, 0, 0, 0, 0], 23), // 2001:4800::/23
    ([0x2001, 0x4a00, 0, 0, 0, 0, 0, 0], 23), // 2001:4a00::/23
    ([0x2001, 0x4c00, 0, 0, 0, 0, 0, 0], 23), // 2001:4c00::/23
    ([0x2001, 0x5000, 0, 0, 0, 0, 0, 0], 20), // 2001:5000::/20
    ([0x2001, 0x8000, 0, 0, 0, 0, 0, 0], 19), // 2001:8000::/19
    ([0x2001, 0xa000, 0, 0, 0, 0, 0, 0], 20), // 2001:a000::/20
    ([0x2001, 0xb000, 0, 0, 0, 0, 0, 0], 20), // 2001:b000::/20
    // 2002::/16 and 2003::/16
    ([0x2002, 0, 0, 0, 0, 0, 0, 0], 16), // 2002::/16 (6to4, still denylisted)
    ([0x2003, 0, 0, 0, 0, 0, 0, 0], 18), // 2003::/18
    // 2400::/12 .. 2c00::/12
    ([0x2400, 0, 0, 0, 0, 0, 0, 0], 12), // 2400::/12
    ([0x2410, 0, 0, 0, 0, 0, 0, 0], 12), // 2410::/12
    ([0x2600, 0, 0, 0, 0, 0, 0, 0], 12), // 2600::/12
    ([0x2610, 0, 0, 0, 0, 0, 0, 0], 23), // 2610::/23
    ([0x2620, 0, 0, 0, 0, 0, 0, 0], 23), // 2620::/23
    ([0x2630, 0, 0, 0, 0, 0, 0, 0], 12), // 2630::/12
    ([0x2800, 0, 0, 0, 0, 0, 0, 0], 12), // 2800::/12
    ([0x2a00, 0, 0, 0, 0, 0, 0, 0], 12), // 2a00::/12
    ([0x2a10, 0, 0, 0, 0, 0, 0, 0], 12), // 2a10::/12
    ([0x2c00, 0, 0, 0, 0, 0, 0, 0], 12), // 2c00::/12
];

/// AS112 direct-delegation block `2620:4f:8000::/48`.
///
/// `2620:4f:8000::/48` is a globally reachable IANA special-purpose
/// allocation. It is contained within the broader RIR allocation
/// `2620::/23`, so the corresponding `ALLOCATED` row already covers it. The
/// explicit constant documents and preserves the intended AS112 policy
/// independently of the broader allocation list. Update only after re-checking
/// the special-purpose registry.
const IANA_AS112_GLOBAL_UNICAST_V6: ([u16; 8], u8) = ([0x2620, 0x004f, 0x8000, 0, 0, 0, 0, 0], 48);

/// True when `v6` belongs to an IANA Global Unicast allocation with status
/// `ALLOCATED`, or to the explicitly preserved AS112 special-purpose block.
///
/// AS112 `2620:4f:8000::/48` is contained within `2620::/23`, so the
/// `ALLOCATED` check already accepts it. The explicit branch documents and
/// preserves the intended AS112 policy independently of the broader RIR row.
///
/// `ALLOCATED` means the block has been assigned to an RIR/IETF; it does not
/// prove that an individual address is registered, routable or safe. Callers
/// must still apply [`is_v6_reserved`].
fn is_iana_allocated_global_unicast(v6: &std::net::Ipv6Addr) -> bool {
    let (as112_network, as112_prefix) = IANA_AS112_GLOBAL_UNICAST_V6;
    ipv6_in(v6, as112_network, as112_prefix)
        || IANA_ALLOCATED_GLOBAL_UNICAST_V6
            .iter()
            .any(|(network, prefix)| ipv6_in(v6, *network, *prefix))
}

/// True when `ip` is a routable public address. Every private / loopback /
/// link-local / unspecified / broadcast / multicast / reserved address is
/// rejected — this is the SSRF hard-line predicate.
///
/// IPv4-mapped IPv6 addresses (e.g. `::ffff:127.0.0.1`), legacy IPv4-compatible
/// forms (`::127.0.0.1`) and the well-known NAT64 prefix are unwrapped to their
/// embedded IPv4 and judged by IPv4 rules, so a private IPv4 smuggled through
/// the IPv6 namespace cannot bypass the guard. Those representations are
/// handled before the Global Unicast check because they intentionally live
/// outside `2000::/3`.
///
/// Every remaining IPv6 destination must belong to the IANA Global Unicast
/// block `2000::/3` and to at least one `ALLOCATED` range. Unlisted space is
/// reserved by IANA for future allocation. The special-purpose denylist is
/// still applied inside allocated space: neither membership test is a safety
/// guarantee.
fn is_public_ip(ip: std::net::IpAddr) -> bool {
    if let std::net::IpAddr::V6(v6) = ip {
        // IPv4-mapped addresses (`::ffff:0:0/96`) and the legacy
        // IPv4-compatible `::/96` form carry an IPv4 destination.
        if let Some(v4) = v6.to_ipv4_mapped() {
            return is_public_ip(std::net::IpAddr::V4(v4));
        }
        if ipv6_in(&v6, [0, 0, 0, 0, 0, 0, 0, 0], 96) {
            let octets = v6.octets();
            let v4 = std::net::Ipv4Addr::new(octets[12], octets[13], octets[14], octets[15]);
            return is_public_ip(std::net::IpAddr::V4(v4));
        }
        // The rest of `::/64` is not an IPv4-compatible address; it is
        // unspecified/reserved space and must not become a public destination
        // merely because its low 32 bits happen to look like a public IPv4.
        if ipv6_in(&v6, [0, 0, 0, 0, 0, 0, 0, 0], 64) {
            return false;
        }
        if let Some(v4) = nat64_well_known_ipv4(&v6) {
            return is_public_ip(std::net::IpAddr::V4(v4));
        }
        // Ordinary IPv6 destinations must be inside the IANA Global Unicast
        // block `2000::/3`. IPv4-mapped, IPv4-compatible and NAT64 forms were
        // handled above because they intentionally fall outside this range.
        if !ipv6_in(&v6, [0x2000, 0, 0, 0, 0, 0, 0, 0], 3) {
            return false;
        }
        // `2000::/3` contains large ranges that IANA has not allocated and
        // keeps reserved. Only blocks listed as ALLOCATED are ordinary public
        // destinations; the denylist is applied afterwards.
        if !is_iana_allocated_global_unicast(&v6) {
            return false;
        }
        if is_v6_reserved(&v6) {
            return false;
        }

        let seg = v6.segments();
        let unique_local = (seg[0] & 0xfe00) == 0xfc00;
        let link_local = (seg[0] & 0xffc0) == 0xfe80;
        return !(v6.is_loopback()
            || v6.is_multicast()
            || v6.is_unspecified()
            || unique_local
            || link_local);
    }

    match ip {
        std::net::IpAddr::V4(v4) => {
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || is_v4_reserved(&v4)
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_unspecified())
        }
        std::net::IpAddr::V6(_) => unreachable!("IPv6 was handled above"),
    }
}

/// Additional IPv4 special-purpose / documentation / reserved ranges. This is
/// deliberately conservative for SSRF: the destination must be ordinary global
/// unicast, not a local, service, documentation, benchmarking or relay address.
///
/// `192.0.0.0/24` is blocked as a whole even though IANA grants more specific
/// globally reachable roles to `.9`/`.10`; this broader existing policy is kept
/// and is stricter than the registry.
///
/// `192.31.196.0/24`, `192.52.193.0/24` and `192.175.48.0/24` are globally
/// reachable special-purpose allocations and remain allowed as public
/// destinations. `198.0.0.0/24` is an existing, broader-than-IANA guard kept
/// for compatibility with the previous policy; the rest of `198.0.0.0/16` is
/// ordinary public space unless covered by a specific IANA special-purpose
/// range (for example `198.18.0.0/15` benchmarking and
/// `198.51.100.0/24` documentation).
fn is_v4_reserved(v4: &std::net::Ipv4Addr) -> bool {
    ipv4_in(v4, [0, 0, 0, 0], 8) // 0.0.0.0/8 "this network"
        || ipv4_in(v4, [100, 64, 0, 0], 10) // 100.64.0.0/10 shared address space
        || ipv4_in(v4, [192, 0, 0, 0], 24) // IETF protocol assignments
        || ipv4_in(v4, [192, 0, 2, 0], 24) // TEST-NET-1
        || ipv4_in(v4, [192, 88, 99, 0], 24) // deprecated 6to4 relay anycast
        || ipv4_in(v4, [198, 0, 0, 0], 24) // existing conservative /24 guard
        || ipv4_in(v4, [198, 18, 0, 0], 15) // benchmarking
        || ipv4_in(v4, [198, 51, 100, 0], 24) // TEST-NET-2
        || ipv4_in(v4, [203, 0, 113, 0], 24) // TEST-NET-3
        || ipv4_in(v4, [240, 0, 0, 0], 4) // reserved / future use
}

/// Every DNS answer of a page-asset host must be a public address. A mixed
/// answer is rejected outright: accepting only the public entries would leave
/// the hostname free to choose a private address when the OS/reqwest resolves
/// it again.
fn validate_page_asset_addrs(addrs: &[std::net::IpAddr]) -> Result<(), String> {
    if addrs.is_empty() {
        return Err("Host resolved to no addresses".to_string());
    }
    if !addrs.iter().all(|ip| is_public_ip(*ip)) {
        return Err("Refusing to fetch from a private address".to_string());
    }
    Ok(())
}

/// Resolve the hostname taken from the already validated URL and return the
/// exact hostname plus the validated addresses for reqwest pinning. IP
/// literals are checked directly; hostnames are resolved to all of their
/// addresses. No second hand-written host extraction is involved.
async fn resolve_page_asset_target(
    url: &reqwest::Url,
) -> Result<(String, Vec<std::net::IpAddr>), String> {
    let host = page_asset_host(url)?;
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if !is_public_ip(ip) {
            return Err("Refusing to fetch from a private address".to_string());
        }
        return Ok((host, vec![ip]));
    }
    let host_lookup = host.clone();
    // System getaddrinfo runs on Tokio's blocking pool. The whole-request
    // deadline in `cmd_fetch_page_asset` bounds how long this is awaited and
    // stops all redirect/request/body work after it expires. Tokio cannot
    // abort an already-running OS resolver call, so that blocking worker may
    // finish in the background; it is never allowed to start another hop or
    // send a request after the deadline.
    let ips = tokio::task::spawn_blocking(move || {
        use std::net::ToSocketAddrs;
        match (host_lookup.as_str(), 443u16).to_socket_addrs() {
            Ok(addrs) => {
                let ips: Vec<std::net::IpAddr> = addrs.map(|addr| addr.ip()).collect();
                validate_page_asset_addrs(&ips)?;
                Ok(ips)
            }
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())??;
    Ok((host, ips))
}

/// Resolve one redirect Location against the current URL and validate it with
/// the same parser as the initial URL. The raw Location is checked before
/// joining so a backslash/control character cannot be normalised away by the
/// URL crate before it reaches the request.
fn page_asset_redirect(current: &reqwest::Url, location: &str) -> Result<reqwest::Url, String> {
    reject_ambiguous_url_text(location)?;
    let location = location.trim();
    if location.is_empty() {
        return Err("Empty redirect location".to_string());
    }
    let next = current
        .join(location)
        .map_err(|_| "Invalid redirect location".to_string())?;
    validate_page_asset_url_object(&next)?;
    Ok(next)
}

/// GET a URL through a client that pins `host` to the validated `addrs`.
///
/// The client choice is made before the request: an HTTP proxy cannot enforce
/// a locally validated IP for a hostname (the proxy resolves the CONNECT
/// target again), so that path falls back to a direct pinned connection unless
/// proxy-only mode forbids it. SOCKS4/5 use local DNS and therefore keep the
/// pin, and IP-literal targets cannot be rebound at all.
async fn send_pinned(
    url: &reqwest::Url,
    host: &str,
    addrs: &[std::net::IpAddr],
) -> Result<reqwest::Response, String> {
    let client = crate::download::page_asset_pinned_client(host, addrs)
        .map_err(|error| error.to_string())?;
    client
        .get(url.clone())
        .send()
        .await
        .map_err(|error| error.to_string())
}

/// Read a response body with a hard streaming cap. Unlike `Response::bytes()`
/// this never buffers more than `max_bytes`: a chunked or lying server cannot
/// force an allocation above the cap, and a broken stream is a clean refusal.
async fn read_capped_body(resp: reqwest::Response, max_bytes: usize) -> Option<Vec<u8>> {
    use futures::StreamExt;

    if let Some(length) = resp.content_length() {
        if length > max_bytes as u64 {
            return None;
        }
    }
    let capacity = resp.content_length().unwrap_or(0).min(max_bytes as u64) as usize;
    let mut body = Vec::with_capacity(capacity);
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => {
                tracing::debug!(
                    target: "launcher",
                    "Page asset stream failed: {}",
                    error
                );
                return None;
            }
        };
        if chunk.len() > max_bytes.saturating_sub(body.len()) {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(body)
}

/// Classify a fetched page asset from its actual bytes. Only raster formats
/// that the launcher's WebView2 renderer is expected to display are accepted;
/// SVG/XML content and URL extensions are never trusted as a MIME source.
fn page_asset_mime(bytes: &[u8], _url: &reqwest::Url) -> Option<&'static str> {
    const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.starts_with(PNG_SIGNATURE) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    // Anything else, including SVG, XML-like content, AVIF, BMP and unknown
    // data, is rejected. In particular, a `.png`/`.webp`/... extension is not
    // enough: the signature must confirm the type.
    None
}

const PAGE_ASSET_MAX_BYTES: usize = 10 * 1024 * 1024;
const PAGE_ASSET_MAX_REDIRECTS: usize = 5;

/// Follow redirects manually so every hop is parsed, DNS-validated and pinned
/// before the next request goes out. `fetcher` performs one pinned hop; the
/// production command supplies resolve+send, while tests can inject a local
/// HTTP responder without weakening URL validation in this loop.
async fn fetch_page_asset_inner<F, Fut>(
    raw_url: &str,
    mut fetcher: F,
) -> Result<Option<String>, String>
where
    F: FnMut(reqwest::Url) -> Fut,
    Fut: std::future::Future<Output = Result<reqwest::Response, String>>,
{
    let mut current = validate_page_asset_url(raw_url)?;
    let mut response = None;
    for _ in 0..=PAGE_ASSET_MAX_REDIRECTS {
        let resp = fetcher(current.clone()).await?;
        if resp.status().is_redirection() {
            let Some(location) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
            else {
                return Ok(None);
            };
            let next = match page_asset_redirect(&current, location) {
                Ok(next) => next,
                Err(error) => {
                    tracing::debug!(
                        target: "launcher",
                        "Refused page asset redirect: {}",
                        error
                    );
                    return Ok(None);
                }
            };
            current = next;
            continue;
        }
        response = Some((resp, current));
        break;
    }
    let Some((resp, final_url)) = response else {
        // Too many redirects — give up quietly like other non-fatal cases.
        return Ok(None);
    };
    if !resp.status().is_success() {
        return Ok(None);
    }
    let Some(bytes) = read_capped_body(resp, PAGE_ASSET_MAX_BYTES).await else {
        return Ok(None);
    };
    let Some(mime) = page_asset_mime(&bytes, &final_url) else {
        return Ok(None);
    };
    let b64 = crate::commands::mods::base64_encode_pub(&bytes);
    Ok(Some(format!("data:{};base64,{}", mime, b64)))
}

/// Run the whole asset fetch (every redirect hop, DNS wait, response headers
/// and body streaming) under one shared deadline. A timeout is a clean
/// refusal (`Ok(None)`), never a partial/successful asset. Dropping the
/// future at the deadline stops all further hops and closes in-flight HTTP
/// work; an OS `getaddrinfo` call already running in the blocking pool cannot
/// be cancelled by Tokio and is documented in `resolve_page_asset_target`.
async fn fetch_page_asset_with_deadline<F, Fut>(
    raw_url: &str,
    deadline: std::time::Duration,
    fetcher: F,
) -> Result<Option<String>, String>
where
    F: FnMut(reqwest::Url) -> Fut,
    Fut: std::future::Future<Output = Result<reqwest::Response, String>>,
{
    match tokio::time::timeout(deadline, fetch_page_asset_inner(raw_url, fetcher)).await {
        Ok(result) => result,
        Err(_) => {
            tracing::debug!(
                target: "launcher",
                "Page asset request exceeded its total deadline"
            );
            Ok(None)
        }
    }
}

/// Fetch a description-page asset (screenshot, banner, badge) from ANY public
/// host and return it as a base64 data URL. The webview honors only the
/// system proxy without our proxy->direct fallback, so images embedded in
/// Modrinth/CurseForge markdown often fail to render when loaded directly.
///
/// Security invariant: one `reqwest::Url` is the source of truth for the
/// scheme, hostname, port and userinfo check, for DNS resolution and for the
/// `resolve()` pin used by the actual request. Redirects repeat the whole
/// validation/pinning cycle manually.
#[tauri::command]
pub async fn cmd_fetch_page_asset(url: String) -> Result<Option<String>, String> {
    let fetcher = |current: reqwest::Url| async move {
        let (host, addrs) = resolve_page_asset_target(&current).await?;
        send_pinned(&current, &host, &addrs).await
    };
    fetch_page_asset_with_deadline(&url, crate::download::REQUEST_TIMEOUT, fetcher).await
}

#[cfg(test)]
mod page_asset_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn public_v4() -> std::net::IpAddr {
        "8.8.8.8".parse().unwrap()
    }

    fn public_v6() -> std::net::IpAddr {
        "2606:4700:4700::1111".parse().unwrap()
    }

    fn private_v4() -> std::net::IpAddr {
        "127.0.0.1".parse().unwrap()
    }

    fn mapped_private_v6() -> std::net::IpAddr {
        "::ffff:127.0.0.1".parse().unwrap()
    }

    #[test]
    fn rejects_ssrf_shaped_initial_urls() {
        for bad in [
            r"https://internal.corp\@public.example/x",
            r"https://public.example\@127.0.0.1/x",
            "https://user@public.example/x",
            "https://user:password@public.example/x",
            "https://public.example:8443/x",
            "http://public.example/x",
            "https://public.example/\u{0}",
        ] {
            assert!(
                validate_page_asset_url(bad).is_err(),
                "URL must be rejected before any request: {bad:?}"
            );
        }
    }

    #[test]
    fn accepts_normal_https_and_explicit_443() {
        for good in [
            "https://public.example/logo.png",
            "https://public.example:443/logo.png",
            "https://public.example/path?query=1#fragment",
            "https://[2606:4700:4700::1111]/logo.png",
        ] {
            assert!(
                validate_page_asset_url(good).is_ok(),
                "valid page-asset URL was rejected: {good}"
            );
        }
        let url = validate_page_asset_url("https://[2606:4700:4700::1111]/x").unwrap();
        assert_eq!(page_asset_host(&url).unwrap(), "2606:4700:4700::1111");
        let url = validate_page_asset_url("https://public.example/x").unwrap();
        assert_eq!(page_asset_host(&url).unwrap(), "public.example");
    }

    #[tokio::test]
    async fn rejects_private_and_mapped_ip_literals_without_dns() {
        for raw in [
            "https://127.0.0.1/x",
            "https://10.0.0.1/x",
            "https://192.168.1.1/x",
            "https://169.254.1.1/x",
            "https://[::1]/x",
            "https://[::ffff:127.0.0.1]/x",
        ] {
            let url = validate_page_asset_url(raw).unwrap();
            assert!(
                resolve_page_asset_target(&url).await.is_err(),
                "private IP literal must be refused: {raw}"
            );
        }
        let url = validate_page_asset_url("https://8.8.8.8/x").unwrap();
        let (host, addrs) = resolve_page_asset_target(&url).await.unwrap();
        assert_eq!(host, "8.8.8.8");
        assert_eq!(addrs, vec![public_v4()]);
    }

    #[test]
    fn address_policy_rejects_empty_mixed_and_private_dns_answers() {
        assert!(validate_page_asset_addrs(&[]).is_err());
        assert!(validate_page_asset_addrs(&[public_v4()]).is_ok());
        assert!(validate_page_asset_addrs(&[public_v4(), public_v6()]).is_ok());
        assert!(validate_page_asset_addrs(&[public_v4(), private_v4()]).is_err());
        assert!(validate_page_asset_addrs(&[public_v6(), mapped_private_v6()]).is_err());
        assert!(validate_page_asset_addrs(&[public_v4(), "100.64.0.1".parse().unwrap(),]).is_err());
        assert!(
            validate_page_asset_addrs(&[public_v6(), "64:ff9b::a9fe:a9fe".parse().unwrap(),])
                .is_err()
        );
        // A public IPv4 answer must not make a forbidden IPv6 answer usable.
        assert!(validate_page_asset_addrs(&[public_v4(), "1::1".parse().unwrap()]).is_err());
        // IPv6 answers outside Global Unicast poison the whole validated set.
        assert!(validate_page_asset_addrs(&[public_v6(), "fe00::1".parse().unwrap()]).is_err());
        // Global Unicast but IANA-unallocated space is also refused.
        assert!(validate_page_asset_addrs(&[public_v4(), "2000::1".parse().unwrap()]).is_err());
        assert!(validate_page_asset_addrs(&[
            public_v6(),
            "3fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff".parse().unwrap(),
        ])
        .is_err());
        // An ALLOCATED range that the special-purpose denylist blocks is
        // still refused as part of a DNS answer set.
        assert!(validate_page_asset_addrs(&[public_v4(), "2001:db8::1".parse().unwrap()]).is_err());
        // A fully valid allocated mix remains accepted.
        assert!(validate_page_asset_addrs(&[public_v4(), "2001:200::1".parse().unwrap(),]).is_ok());
    }

    #[test]
    fn redirects_revalidate_scheme_host_port_and_userinfo() {
        let base = reqwest::Url::parse("https://public.example/start").unwrap();
        for good in [
            "/logo.png",
            "https://public.example/logo.png",
            "//public.example/logo.png",
            "?image=logo.png",
        ] {
            assert!(
                page_asset_redirect(&base, good).is_ok(),
                "valid redirect was rejected: {good}"
            );
        }
        for bad in [
            "http://public.example/logo.png",
            "https://user@public.example/logo.png",
            "https://public.example:8443/logo.png",
            r"https://public.example\@127.0.0.1/logo.png",
            "https://public.example/\u{0}",
        ] {
            assert!(
                page_asset_redirect(&base, bad).is_err(),
                "unsafe redirect was accepted: {bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn redirect_to_private_ip_is_refused_before_request() {
        let base = reqwest::Url::parse("https://public.example/start").unwrap();
        for location in ["https://127.0.0.1/x", "https://[::1]/x"] {
            let next = page_asset_redirect(&base, location).unwrap();
            assert!(
                resolve_page_asset_target(&next).await.is_err(),
                "redirect target must be refused: {location}"
            );
        }
    }

    async fn spawn_http_response(response: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 2048];
            let _ = socket.read(&mut request).await;
            let _ = socket.write_all(&response).await;
            let _ = socket.shutdown().await;
        });
        format!("http://{address}/asset")
    }

    fn response_with_length(body: &[u8]) -> Vec<u8> {
        let mut response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(body);
        response
    }

    fn chunked_response(chunks: &[&[u8]]) -> Vec<u8> {
        let mut response =
            b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
                .to_vec();
        for chunk in chunks {
            response.extend_from_slice(format!("{:X}\r\n", chunk.len()).as_bytes());
            response.extend_from_slice(chunk);
            response.extend_from_slice(b"\r\n");
        }
        response.extend_from_slice(b"0\r\n\r\n");
        response
    }

    async fn fetch_response(url: &str) -> reqwest::Response {
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(url)
            .send()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn streams_small_body_within_limit() {
        let url = spawn_http_response(response_with_length(b"PNG!")).await;
        let response = fetch_response(&url).await;
        assert_eq!(
            read_capped_body(response, 1024).await.as_deref(),
            Some(b"PNG!".as_slice())
        );
    }

    #[tokio::test]
    async fn rejects_content_length_above_limit_before_body() {
        let url = spawn_http_response(response_with_length(&vec![b'x'; 2048])).await;
        let response = fetch_response(&url).await;
        assert!(read_capped_body(response, 1024).await.is_none());
    }

    #[tokio::test]
    async fn rejects_chunked_body_without_content_length_above_limit() {
        let first = vec![b'a'; 900];
        let second = vec![b'b'; 900];
        let url = spawn_http_response(chunked_response(&[&first, &second])).await;
        let response = fetch_response(&url).await;
        assert!(read_capped_body(response, 1024).await.is_none());
    }

    #[tokio::test]
    async fn rejects_single_oversized_chunk_without_buffering_it() {
        let chunk = vec![b'z'; 4096];
        let url = spawn_http_response(chunked_response(&[&chunk])).await;
        let response = fetch_response(&url).await;
        assert!(read_capped_body(response, 1024).await.is_none());
    }

    #[tokio::test]
    async fn rejects_truncated_body_as_a_clean_failure() {
        let mut response =
            b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 100\r\nConnection: close\r\n\r\n"
                .to_vec();
        response.extend_from_slice(b"short");
        let url = spawn_http_response(response).await;
        let response = fetch_response(&url).await;
        assert!(read_capped_body(response, 1024).await.is_none());
    }

    #[tokio::test]
    async fn concurrent_streaming_caps_are_each_enforced() {
        let mut urls = Vec::new();
        for size in [2048usize, 4096, 8192] {
            urls.push(spawn_http_response(response_with_length(&vec![b'x'; size])).await);
        }
        let responses = futures::future::join_all(urls.iter().map(|url| fetch_response(url))).await;
        let bodies = futures::future::join_all(
            responses
                .into_iter()
                .map(|response| read_capped_body(response, 1024)),
        )
        .await;
        assert!(bodies.iter().all(Option::is_none));
    }

    fn page_asset_test_url(path: &str) -> reqwest::Url {
        reqwest::Url::parse(&format!("https://example.com/{path}")).unwrap()
    }

    #[test]
    fn page_asset_mime_accepts_only_proven_raster_signatures() {
        assert_eq!(
            page_asset_mime(
                b"\x89PNG\r\n\x1a\npayload",
                &page_asset_test_url("image.png")
            ),
            Some("image/png")
        );
        assert_eq!(
            page_asset_mime(&[0xFF, 0xD8, 0xFF, 0xE0], &page_asset_test_url("image.jpg")),
            Some("image/jpeg")
        );
        assert_eq!(
            page_asset_mime(b"GIF87apayload", &page_asset_test_url("image.gif")),
            Some("image/gif")
        );
        assert_eq!(
            page_asset_mime(b"GIF89apayload", &page_asset_test_url("image.gif")),
            Some("image/gif")
        );
        assert_eq!(
            page_asset_mime(
                b"RIFF\x00\x00\x00\x00WEBPpayload",
                &page_asset_test_url("image.webp")
            ),
            Some("image/webp")
        );
    }

    #[test]
    fn page_asset_mime_rejects_svg_xml_and_unknown_formats() {
        for bytes in [
            b"<svg></svg>".as_slice(),
            b"<?xml version=\"1.0\"?><svg></svg>".as_slice(),
            b"<html><script>alert(1)</script></html>".as_slice(),
            b"BM....".as_slice(),
            b"\x00\x00\x00\x18ftypavif".as_slice(),
            b"".as_slice(),
            b"GIF8".as_slice(),
            b"\x89PNG".as_slice(),
        ] {
            assert_eq!(
                page_asset_mime(bytes, &page_asset_test_url("image.png")),
                None
            );
        }
    }

    #[test]
    fn page_asset_mime_uses_signature_not_extension() {
        assert_eq!(
            page_asset_mime(
                b"\x89PNG\r\n\x1a\npayload",
                &page_asset_test_url("image.svg")
            ),
            Some("image/png")
        );
        assert_eq!(
            page_asset_mime(b"<svg></svg>", &page_asset_test_url("image.png")),
            None
        );
        assert_eq!(
            page_asset_mime(b"<svg></svg>", &page_asset_test_url("image.svg")),
            None
        );
        assert_eq!(
            page_asset_mime(
                b"\x00\x00\x00\x18ftypavif",
                &page_asset_test_url("image.avif")
            ),
            None
        );
    }

    fn redirect_response(location: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .into_bytes()
    }

    /// Local plain-HTTP responder used only by the injected test fetcher; the
    /// production fetcher still goes through HTTPS/DNS/SSRF validation.
    async fn spawn_scripted_server(
        responses: Vec<(u64, Vec<u8>)>,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let task_hits = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let hits = task_hits.clone();
                let responses = responses.clone();
                tokio::spawn(async move {
                    let mut request = [0u8; 2048];
                    let _ = socket.read(&mut request).await;
                    let index = hits.fetch_add(1, Ordering::SeqCst);
                    let (delay_ms, response) = responses
                        .get(index)
                        .or_else(|| responses.last())
                        .expect("at least one scripted response");
                    if *delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(*delay_ms)).await;
                    }
                    let _ = socket.write_all(response).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        (format!("http://{address}"), hits)
    }

    #[tokio::test]
    async fn total_deadline_covers_all_redirects_and_returns_none_on_timeout() {
        let (base, hits) = spawn_scripted_server(vec![(120, redirect_response("/next"))]).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let fetcher = move |url: reqwest::Url| {
            let client = client.clone();
            let target = format!("{base}{}", url.path());
            async move {
                client
                    .get(target)
                    .send()
                    .await
                    .map_err(|error| error.to_string())
            }
        };
        let started = std::time::Instant::now();
        let result = fetch_page_asset_with_deadline(
            "https://public.example/start",
            std::time::Duration::from_millis(220),
            fetcher,
        )
        .await;
        let elapsed = started.elapsed();
        assert!(
            result.unwrap().is_none(),
            "a timed-out asset must be a clean refusal, not success"
        );
        assert!(
            elapsed < std::time::Duration::from_millis(550),
            "deadline must cover the whole redirect chain, elapsed={elapsed:?}"
        );
        assert!(
            hits.load(std::sync::atomic::Ordering::SeqCst) < 6,
            "the full six-request redirect chain must not run"
        );
        // Once the deadline aborts the loop, no detached continuation starts
        // another hop after the call has returned.
        let hits_at_return = hits.load(std::sync::atomic::Ordering::SeqCst);
        tokio::time::sleep(std::time::Duration::from_millis(180)).await;
        assert_eq!(
            hits.load(std::sync::atomic::Ordering::SeqCst),
            hits_at_return,
            "no further redirect hop may run after timeout"
        );
    }

    #[tokio::test]
    async fn redirect_chain_within_deadline_still_returns_asset() {
        let png = b"\x89PNG\r\n\x1a\npayload";
        let (base, hits) = spawn_scripted_server(vec![
            (0, redirect_response("/final.png")),
            (0, response_with_length(png)),
        ])
        .await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let fetcher = move |url: reqwest::Url| {
            let client = client.clone();
            let target = format!("{base}{}", url.path());
            async move {
                client
                    .get(target)
                    .send()
                    .await
                    .map_err(|error| error.to_string())
            }
        };
        let result = fetch_page_asset_with_deadline(
            "https://public.example/start",
            std::time::Duration::from_secs(2),
            fetcher,
        )
        .await
        .unwrap()
        .expect("asset should be returned");
        assert!(result.starts_with("data:image/png;base64,"));
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
}
/// Persistence remains `cmd_save_config`; this lets the parent/child switches
/// take effect immediately while the user is editing them.
#[tauri::command]
pub fn cmd_apply_proxy_policy(
    proxy_enabled: bool,
    use_system_proxy: bool,
    proxy_addr: String,
    proxy_port: u16,
    proxy_only: bool,
) {
    let proxy = crate::config::proxy_url_from(proxy_enabled, &proxy_addr, proxy_port);
    crate::download::set_global_proxy_policy(proxy_enabled, use_system_proxy, proxy, proxy_only);
}

/// Check for launcher updates by fetching `latest.json` from GitHub through
/// the launcher's HTTP stack (proxy first, direct fallback unless proxy-only
/// mode is enabled). The URL is hardcoded here so the renderer cannot abuse
/// this as an SSRF proxy; doing it in the backend (instead of a webview
/// `fetch`) means users behind proxies that block raw.githubusercontent.com
/// still get update checks.
#[tauri::command]
pub async fn cmd_check_latest_version() -> Result<Option<String>, String> {
    const LATEST_JSON_URL: &str =
        "https://raw.githubusercontent.com/veb898-cyber/VoidLauncher/main/latest.json";
    let client = crate::download::global_http_client().map_err(|e| e.to_string())?;
    let resp = crate::download::send_with_fallback(
        client
            .get(LATEST_JSON_URL)
            .timeout(std::time::Duration::from_secs(15)),
    )
    .await
    .map_err(|e| format!("Update check failed: {}", e))?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let text = resp.text().await.map_err(|e| e.to_string())?;
    let v = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|j| j.get("version").and_then(|v| v.as_str()).map(String::from));
    Ok(v)
}

/// Proxy policy the Tauri updater plugin must follow.
///
/// The plugin's JS API accepts a proxy URL but cannot force a direct
/// connection, so the renderer orchestrates the attempts:
/// - `enabled=false`: direct only, regardless of `proxy_only`.
/// - `enabled=true`, `proxy_url=Some`: proxy first; retry direct only when
///   `proxy_only=false`.
/// - `enabled=true`, `proxy_only=true`, `proxy_url=None`: refuse the request
///   without calling the plugin (no proxy configured/unusable).
/// - `enabled=true`, `proxy_only=false`, `proxy_url=None`: direct only — the
///   proxy attempt is treated as already failed.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterProxyPolicy {
    pub enabled: bool,
    pub proxy_only: bool,
    pub proxy_url: Option<String>,
}

/// Effective proxy policy for HTTP clients outside `download.rs` — currently
/// the Tauri updater plugin, which has its own HTTP stack and accepts a proxy
/// option. The scheme is resolved first so a SOCKS proxy is passed correctly.
#[tauri::command]
pub async fn cmd_updater_proxy_policy() -> UpdaterProxyPolicy {
    crate::download::ensure_proxy_resolved().await;
    let enabled = crate::download::proxy_enabled();
    if !enabled {
        return UpdaterProxyPolicy {
            enabled: false,
            proxy_only: false,
            proxy_url: None,
        };
    }
    let proxy_only = crate::download::proxy_only_enabled();
    let proxy_url = crate::download::proxy_client_url().ok().flatten();
    UpdaterProxyPolicy {
        enabled: true,
        proxy_only,
        proxy_url,
    }
}

// ==================== Launch State Commands ====================

/// Return the names of all instances whose game processes are currently
/// running. Reconciles persisted pid files with the live process table so a
/// game orphaned by a launcher restart/update still shows its "Running"
/// badge (and blocks a second launch of the same instance).
///
/// Instances that are only *starting* (launch preparation in flight, no
/// process yet) are deliberately not reported here: they are not running
/// games, and a Stop button for them would be a lie.
#[tauri::command]
pub fn cmd_get_launch_state(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let data_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.data_dir.clone()
    };
    let mut running = state.launches.running_instances();
    // A registry entry can outlive its process when the exit watcher missed an
    // event. Re-verify the recorded identity before reporting it; a provably
    // dead/reused PID is healed here instead of keeping the UI stuck.
    running.retain(|name| {
        let Some(identity) = state.launches.process_identity(name) else {
            return true;
        };
        if crate::running_state::identity_is_dead(&identity) {
            state.launches.clear_running(name);
            false
        } else {
            true
        }
    });
    // Only games whose recorded process identity matches the live process are
    // adopted; a legacy or mismatched record is not presented as a running
    // game (and could be an unrelated process that received a recycled pid).
    for game in crate::running_state::scan_live_games(&data_dir) {
        state
            .launches
            .adopt_running(&game.instance, game.identity());
        if !running.iter().any(|n| n == &game.instance) {
            running.push(game.instance);
        }
    }
    running.sort();
    Ok(running)
}

// ==================== Cache Commands ====================

/// Why clearing the shared Minecraft cache is not allowed right now.
///
/// This backend check is independent of the UI warning: the renderer is not a
/// trust boundary, and a direct IPC call must be refused while a game or a
/// cache-writing operation may still be using `assets/` or `libraries/`.
fn cache_clear_conflict(
    launches: &crate::launch_state::LaunchRegistry,
    data_dir: &std::path::Path,
) -> Option<String> {
    if launches.any_running_or_starting() {
        return Some(
            "Minecraft is running or starting. Close the game and wait for it to exit before clearing the cache."
                .to_string(),
        );
    }
    if launches.any_preparing() {
        return Some(
            "An instance is still being installed or prepared. Wait for setup to finish before clearing the cache."
                .to_string(),
        );
    }
    // Persisted game records for a game left alive across a launcher restart
    // or update. Both verified and unverifiable records block: an unverified
    // record may still be a live game using the cache.
    let scan = crate::running_state::scan_games(data_dir);
    if let Some(game) = scan.confirmed.first() {
        return Some(format!(
            "Minecraft is still running (instance '{}'). Close the game before clearing the cache.",
            game.instance
        ));
    }
    if !scan.unverified.is_empty() {
        return Some(
            "A Minecraft process recorded for this launcher data directory could not be verified. Close Minecraft manually before clearing the cache."
                .to_string(),
        );
    }
    // Best-effort check for a game started outside VoidLauncher that uses this
    // launcher's shared libraries/assets. Unreadable command lines are ignored;
    // the launcher-owned games are covered exactly above.
    if let Some(game) = crate::external_minecraft::external_game_using_cache(data_dir) {
        return Some(format!(
            "A Minecraft process started outside VoidLauncher (PID {}) is using the launcher's libraries or assets. Close it before clearing the cache.",
            game.identity.pid
        ));
    }
    None
}

/// Blocking implementation of cache clearing. The caller must pass the
/// exclusive write lease; it is held until this function returns, including
/// while the filesystem work runs.
pub(crate) fn clear_cache_blocking(
    launches: &crate::launch_state::LaunchRegistry,
    data_dir: &std::path::Path,
    _clear_guard: crate::cache_gate::CacheClearGuard,
    log: &(dyn Fn(&str, &str, &str) + Sync),
) -> Result<u64, String> {
    if let Some(reason) = cache_clear_conflict(launches, data_dir) {
        log("warn", "cache", &reason);
        return Err(reason);
    }
    let mut freed: u64 = 0;
    for subdir in &["assets", "libraries"] {
        let dir = data_dir.join(subdir);
        if dir.exists() {
            let size = dir_size(&dir).unwrap_or(0);
            std::fs::remove_dir_all(&dir).map_err(|e| {
                let msg = format!("Failed to remove {:?}: {}", dir, e);
                log("error", "cache", &msg);
                msg
            })?;
            freed += size;
            log(
                "info",
                "cache",
                &format!("Removed {:?} ({} MB)", dir, size / 1024 / 1024),
            );
        }
    }
    Ok(freed)
}

#[tauri::command]
pub async fn cmd_clear_cache(app: AppHandle, state: State<'_, AppState>) -> Result<u64, String> {
    // Take the exclusive cache write lease first. This serializes parallel
    // clears and closes the race with launch preparation, version installs,
    // loader installs/updates, Repair and Verify, which hold the read lease.
    // The guard moves into the blocking worker so a cancelled command future
    // cannot release it while deletion is still running.
    let clear_guard = crate::cache_gate::try_begin_cache_clear(&state.cache_gate)?;
    let data_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.data_dir.clone()
    };
    let launches = state.launches.clone();

    tauri::async_runtime::spawn_blocking(move || {
        clear_cache_blocking(
            &launches,
            &data_dir,
            clear_guard,
            &|level, target, message| {
                events::emit_log(&app, level, target, message);
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

/// True for a symlink or a Windows reparse point (junction). `dir_size` must
/// not traverse these: the target can be outside the cache tree, can be a
/// user directory, or can form a cycle.
fn is_reparse_or_symlink(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn dir_size(path: &std::path::Path) -> std::io::Result<u64> {
    let mut total = 0u64;
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let meta = std::fs::symlink_metadata(entry.path())?;
        if is_reparse_or_symlink(&meta) {
            continue;
        }
        if meta.is_dir() {
            total += dir_size(&entry.path()).unwrap_or(0);
        } else {
            total += meta.len();
        }
    }
    Ok(total)
}

// ==================== System Commands ====================

#[tauri::command]
pub async fn cmd_detect_system_ram() -> u64 {
    tauri::async_runtime::spawn_blocking(|| {
        use sysinfo::System;
        let mut sys = System::new();
        sys.refresh_memory();
        sys.total_memory() / (1024 * 1024) // Return MB
    })
    .await
    .unwrap_or(0)
}

/// UI language the user picked in the installer's language dialog. The NSIS
/// script stores the choice as a numeric LANGID under the app's per-user key
/// (`Installer Language`, written by our `NSIS_HOOK_POSTINSTALL` hook and
/// cleared by the uninstaller). The frontend calls this exactly once on boot,
/// before the first render, and applies the answer only while no language
/// preference is persisted yet — an explicit choice made later in Settings
/// always wins, because that choice is what gets persisted.
#[cfg(feature = "e2e")]
#[tauri::command]
pub fn cmd_get_installer_language() -> Option<String> {
    // E2E must not read the user's installer-language registry value.
    None
}

#[cfg(not(feature = "e2e"))]
#[tauri::command]
pub fn cmd_get_installer_language() -> Option<String> {
    installer_language()
}

/// Reveal the main window once the initial dark splash HTML/CSS has painted,
/// preventing a blank white WebView2 frame before first paint on Windows.
#[tauri::command]
pub fn cmd_show_main_window(app: tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if !window.is_visible().unwrap_or(false) {
            let _ = window.show();
        }
        let _ = window.set_focus();
    }
}

/// `Some("en" | "ru")` for any English/Russian LANGID (the installer offers
/// exactly those two languages), `None` when the dialog was never shown
/// (portable run, silent install without a stored value) or the stored value
/// is not a language we ship.
#[cfg(any(test, not(feature = "e2e")))]
fn lang_id_to_ui_language(lang_id: u32) -> Option<String> {
    // The low ten bits are the primary language; the rest is the sublanguage
    // (en-US 1033 and en-GB 2057 share 0x09, ru-RU 1049 shares 0x19).
    match lang_id & 0x03FF {
        0x09 => Some("en".to_string()), // LANG_ENGLISH
        0x19 => Some("ru".to_string()), // LANG_RUSSIAN
        _ => None,
    }
}

#[cfg(all(windows, not(feature = "e2e")))]
fn installer_language() -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey(r"Software\voidlauncher\VoidLauncher")
        .ok()?;
    let raw: String = key.get_value("Installer Language").ok()?;
    lang_id_to_ui_language(raw.trim().parse::<u32>().ok()?)
}

#[cfg(all(not(windows), not(feature = "e2e")))]
fn installer_language() -> Option<String> {
    None
}

#[cfg(test)]
mod installer_language_tests {
    use super::lang_id_to_ui_language;

    #[test]
    fn shipped_langids_map_to_shipped_locales() {
        assert_eq!(lang_id_to_ui_language(1033).as_deref(), Some("en")); // en-US
        assert_eq!(lang_id_to_ui_language(2057).as_deref(), Some("en")); // en-GB
        assert_eq!(lang_id_to_ui_language(4105).as_deref(), Some("en")); // en-CA
        assert_eq!(lang_id_to_ui_language(1049).as_deref(), Some("ru")); // ru-RU
    }

    #[test]
    fn unshipped_and_garbage_values_are_ignored() {
        assert_eq!(lang_id_to_ui_language(1031), None); // de-DE
        assert_eq!(lang_id_to_ui_language(2052), None); // zh-CN
        assert_eq!(lang_id_to_ui_language(0), None);
    }
}

#[cfg(test)]
mod cache_tests {
    use super::{cache_clear_conflict, clear_cache_blocking, dir_size};
    use crate::cache_gate::{new_cache_gate, try_begin_cache_clear, try_begin_cache_use};

    fn cache_test_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vl_cache_{}_{}_{}",
            tag,
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cache_test_state(dir: &std::path::Path) -> crate::AppState {
        crate::AppState {
            config: std::sync::Mutex::new(crate::AppConfig {
                data_dir: dir.to_path_buf(),
                ..crate::AppConfig::default()
            }),
            auth_state: std::sync::Mutex::new(crate::auth::AuthState::default()),
            launches: crate::launch_state::LaunchRegistry::new(),
            pack_watcher: std::sync::Mutex::new(None),
            active_sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
            room_state: std::sync::Arc::new(crate::rooms::room_state::RoomStateManager::new(dir)),
            tailscale: crate::rooms::tailscale::TailscaleManager::new(dir.to_path_buf()),
            cache_gate: new_cache_gate(),
        }
    }

    fn seed_cache(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let assets = dir.join("assets");
        let libraries = dir.join("libraries");
        std::fs::create_dir_all(assets.join("objects")).unwrap();
        std::fs::create_dir_all(libraries.join("com")).unwrap();
        std::fs::write(assets.join("objects/a.bin"), b"asset").unwrap();
        std::fs::write(libraries.join("com/lib.jar"), b"library").unwrap();
        (assets, libraries)
    }

    fn run_clear(state: &crate::AppState, dir: &std::path::Path) -> Result<u64, String> {
        let guard = try_begin_cache_clear(&state.cache_gate)?;
        clear_cache_blocking(&state.launches, dir, guard, &|_, _, _| {})
    }

    #[test]
    fn cache_clear_guard_is_exclusive_and_released() {
        let gate = new_cache_gate();
        let first = try_begin_cache_clear(&gate).expect("first clear starts");
        assert!(
            try_begin_cache_clear(&gate).is_err(),
            "a parallel clear must be rejected"
        );
        assert!(
            try_begin_cache_use(&gate).is_err(),
            "an operation using the cache must be rejected during a clear"
        );
        drop(first);

        let use_guard = try_begin_cache_use(&gate).expect("cache use starts");
        assert!(
            try_begin_cache_clear(&gate).is_err(),
            "clearing must be rejected while an operation uses the cache"
        );
        use_guard.release();
        let second = try_begin_cache_clear(&gate).expect("guard is released on drop");
        drop(second);
    }

    #[test]
    fn clear_cache_refuses_running_starting_preparing_and_recorded_games() {
        let dir = cache_test_dir("conflicts");
        let (assets, libraries) = seed_cache(&dir);
        let sentinel = dir.join("instances/keep.txt");
        std::fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
        std::fs::write(&sentinel, b"user-data").unwrap();

        let state = cache_test_state(&dir);

        // Starting launch preparation.
        let token = state.launches.begin_launch("Pack").unwrap();
        let err = run_clear(&state, &dir).expect_err("starting launch must block clearing");
        assert!(err.contains("running or starting"), "got: {err}");
        assert!(assets.exists() && libraries.exists());

        // Running game.
        assert!(state.launches.mark_running("Pack", token, None));
        let err = run_clear(&state, &dir).expect_err("running game must block clearing");
        assert!(err.contains("running or starting"), "got: {err}");
        assert!(assets.exists() && libraries.exists());
        assert!(state.launches.clear_running("Pack"));

        // Instance installation/preparation.
        let prepare = state.launches.begin_prepare("Setup").unwrap();
        let err = run_clear(&state, &dir).expect_err("preparing instance must block clearing");
        assert!(err.contains("installed or prepared"), "got: {err}");
        assert!(assets.exists() && libraries.exists());
        assert!(state.launches.release("Setup", prepare));

        // Persisted launch owned by VoidLauncher (orphaned after a restart).
        let running_dir = dir.join("running");
        std::fs::create_dir_all(&running_dir).unwrap();
        let legacy = format!(
            r#"{{"instance":"Orphan","pid":{},"started_at":"{}"}}"#,
            std::process::id(),
            chrono::Local::now().to_rfc3339()
        );
        std::fs::write(running_dir.join("legacy.json"), legacy).unwrap();
        let err =
            run_clear(&state, &dir).expect_err("an unverifiable live record must block clearing");
        assert!(err.contains("could not be verified"), "got: {err}");
        assert!(assets.exists() && libraries.exists());
        std::fs::remove_file(running_dir.join("legacy.json")).unwrap();

        // A verified pid record must also block.
        if let crate::running_state::IdentityProbe::Found(identity) =
            crate::running_state::read_identity(std::process::id())
        {
            crate::running_state::write_pid_file(
                &dir,
                "VerifiedOrphan",
                std::process::id(),
                Some(&identity),
            )
            .unwrap();
            let err =
                run_clear(&state, &dir).expect_err("a confirmed running game must block clearing");
            assert!(err.contains("still running"), "got: {err}");
            assert!(assets.exists() && libraries.exists());
            crate::running_state::remove_pid_file(&dir, "VerifiedOrphan");
        }

        // With no conflicting game/operation the clear succeeds and leaves
        // user instance files untouched.
        let freed =
            run_clear(&state, &dir).expect("clear must succeed when no game is using the cache");
        assert!(freed > 0);
        assert!(!assets.exists());
        assert!(!libraries.exists());
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"user-data");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_cache_refuses_while_a_cache_using_operation_is_active() {
        let dir = cache_test_dir("active_use");
        let (assets, libraries) = seed_cache(&dir);
        let state = cache_test_state(&dir);

        // Simulates launch preparation / install / repair / verify holding
        // the shared cache read lease. Unrelated instance edits are not
        // blocked by this lease.
        let use_guard = try_begin_cache_use(&state.cache_gate).unwrap();
        let edit = state
            .launches
            .begin_edit("Other")
            .expect("independent edit");
        let err = run_clear(&state, &dir).expect_err("active cache user must block clearing");
        assert!(
            err.contains("Cannot clear the cache while another launcher operation"),
            "got: {err}"
        );
        assert!(assets.exists() && libraries.exists());
        assert!(state.launches.release("Other", edit));
        use_guard.release();

        // A parallel clear (write lease already held) is rejected as well.
        let clear = try_begin_cache_clear(&state.cache_gate).unwrap();
        let err = run_clear(&state, &dir).expect_err("parallel clear must be rejected");
        assert!(
            err.contains("Cannot clear the cache while another launcher operation"),
            "got: {err}"
        );
        assert!(assets.exists() && libraries.exists());
        drop(clear);

        // Direct helper also reports a conflict without side effects.
        let token = state.launches.begin_launch("Direct").unwrap();
        assert!(cache_clear_conflict(&state.launches, &dir).is_some());
        assert!(state.launches.release("Direct", token));
        assert!(cache_clear_conflict(&state.launches, &dir).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn dir_size_does_not_follow_a_junction() {
        let base = std::env::temp_dir().join(format!(
            "vl_cache_size_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let assets = base.join("assets");
        let sentinel = base.join("sentinel");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::create_dir_all(&sentinel).unwrap();
        std::fs::write(assets.join("cached.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(sentinel.join("precious.bin"), vec![0u8; 4096]).unwrap();

        let junction = assets.join("junction");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&sentinel)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if !matches!(status, Ok(s) if s.success()) {
            // Some locked-down test hosts disallow junction creation. Do not
            // turn that environment limitation into a false failure.
            std::fs::remove_dir_all(&base).ok();
            return;
        }

        assert_eq!(
            dir_size(&assets).unwrap(),
            100,
            "the junction target must not contribute to the freed size"
        );
        std::fs::remove_dir_all(&base).ok();
    }
}

// ==================== Config Commands ====================

#[tauri::command]
pub fn cmd_get_config(state: State<'_, AppState>) -> Result<AppConfig, String> {
    let config = state.config.lock().map_err(|e| e.to_string())?;
    Ok(config.clone())
}

#[tauri::command]
pub async fn cmd_save_config(
    app: AppHandle,
    state: State<'_, AppState>,
    new_config: AppConfig,
) -> Result<(), String> {
    events::emit_log(&app, "info", "config", "Saving configuration...");
    let total_ram_mb = crate::config::detect_total_ram_mb();
    // Keep the std::sync::MutexGuard in an inner scope: it is not `Send`, so
    // it must be dropped before the async room teardown below.
    let rooms_disabled = {
        let mut config = state.config.lock().map_err(|e| e.to_string())?;
        let previous = config.clone();
        // Turning the experimental Rooms feature off must end an active room
        // gracefully (hostname restored, bridge stopped, state cleared)
        // instead of leaving a hidden listener or a stale room behind.
        let rooms_disabled = previous.rooms_enabled && !new_config.rooms_enabled;
        // The renderer is not a trust boundary for numeric limits: clamp here
        // so a bad IPC payload can never persist a 0 MB / multi-TB heap.
        let mut new_config = new_config;
        new_config.default_memory_mb = new_config
            .default_memory_mb
            .clamp(crate::config::MIN_MEMORY_MB, crate::config::MAX_MEMORY_MB);
        new_config.max_memory_mb = new_config
            .max_memory_mb
            .clamp(crate::config::MIN_MEMORY_MB, crate::config::MAX_MEMORY_MB);
        let gc = new_config.default_gc_preset.trim().to_lowercase();
        new_config.default_gc_preset = match gc.as_str() {
            "standard" | "g1gc" | "zgc" => gc,
            _ => "g1gc".to_string(),
        };
        if !crate::config::AFTER_LAUNCH_ACTIONS.contains(&new_config.after_launch_action.as_str()) {
            new_config.after_launch_action = "do_nothing".to_string();
        }
        new_config
            .validate_memory_and_gc()
            .map_err(|e| e.to_string())?;
        crate::config::validate_memory_cap(
            previous.max_memory_mb,
            new_config.max_memory_mb,
            total_ram_mb,
        )
        .map_err(|e| e.to_string())?;
        crate::config::validate_default_memory_cap(
            previous.default_memory_mb,
            new_config.default_memory_mb,
            total_ram_mb,
        )
        .map_err(|e| e.to_string())?;
        // The renderer does not know about the migration marker; saving
        // settings must not downgrade a current config back to the legacy
        // schema.
        new_config.config_version = crate::config::CONFIG_VERSION;
        *config = new_config;
        if let Err(e) = config.save() {
            // Keep the running session consistent with the disk: a failed
            // write must not leave the launcher using values it did not
            // persist.
            *config = previous;
            return Err(e.to_string());
        }
        crate::download::set_global_proxy_policy(
            config.proxy_enabled,
            config.use_system_proxy(),
            config.proxy_url(),
            config.proxy_only,
        );
        rooms_disabled
    };
    if rooms_disabled {
        if let Err(e) = crate::commands::rooms::teardown_room_session(&state).await {
            events::emit_log(
                &app,
                "error",
                "rooms",
                &format!("Rooms disabled, but session cleanup failed: {}", e),
            );
            events::emit_room_error(&format!(
                "Rooms were disabled, but the previous room could not be fully cleaned up: {}",
                e
            ));
        } else {
            events::emit_log(&app, "info", "rooms", "Rooms disabled: session ended");
        }
    }
    events::emit_log(&app, "info", "config", "Configuration saved");
    Ok(())
}

/// Resolve a path against `base` for folder-open containment. The target is
/// canonicalized (resolving `..`, absolute/drive paths, symlinks/junctions)
/// and must end up strictly inside `base` (or equal to it). If the target
/// does not exist yet it is created first so it can be canonicalized.
///
/// Returns the canonical, contained target path.
fn resolve_open_folder_path(
    base: &std::path::Path,
    target: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    // The data directory itself is trusted and may be missing on the very
    // first settings open. Create it before canonicalizing, but never create
    // the requested target before the containment check below.
    std::fs::create_dir_all(base).map_err(|e| e.to_string())?;
    let base_canon = base
        .canonicalize()
        .map_err(|_| "Access denied: data folder unavailable".to_string())?;

    // Never create a directory before proving that its nearest existing
    // ancestor is inside the data directory. The old code created arbitrary
    // paths first and only then rejected them.
    if !target.exists() {
        let mut ancestor = target;
        while !ancestor.exists() {
            ancestor = ancestor
                .parent()
                .ok_or_else(|| "Access denied: invalid folder path".to_string())?;
        }
        let ancestor_canon = ancestor
            .canonicalize()
            .map_err(|_| "Access denied: invalid folder path".to_string())?;
        if !ancestor_canon.starts_with(&base_canon) {
            return Err("Access denied: folder is outside the launcher data directory".to_string());
        }
        std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    }

    let target_canon = target
        .canonicalize()
        .map_err(|_| "Access denied: invalid folder path".to_string())?;
    if !target_canon.starts_with(&base_canon) {
        return Err("Access denied: folder is outside the launcher data directory".to_string());
    }
    Ok(target_canon)
}

/// Open a folder in the system file manager. Used by the settings page
/// (data folder, game logs). Creates the folder if it does not exist.
///
/// Path containment: the requested path must live inside the launcher's
/// `data_dir` (which already covers `data_dir` itself, `logs/game`, and any
/// other launcher subfolder). This prevents the renderer from opening or
/// creating arbitrary system directories.
#[tauri::command]
pub fn cmd_open_folder(
    state: State<'_, AppState>,
    app: AppHandle,
    path: String,
) -> Result<(), String> {
    let config = state.config.lock().map_err(|e| e.to_string())?;
    let data_dir = config.data_dir.clone();
    drop(config);

    let target_canon = resolve_open_folder_path(&data_dir, std::path::Path::new(&path))?;

    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(target_canon.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod open_folder_tests {
    use super::resolve_open_folder_path;

    #[test]
    fn allows_child_of_base() {
        let tmp = std::env::temp_dir().join(format!("void-open-test-{}", std::process::id()));
        let base = tmp.join("data");
        let child = base.join("logs").join("game");
        std::fs::create_dir_all(&child).unwrap();
        let got = resolve_open_folder_path(&base, &child).unwrap();
        assert!(got.starts_with(base.canonicalize().unwrap()));
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn allows_base_itself() {
        let tmp = std::env::temp_dir().join(format!("void-open-test-base-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let got = resolve_open_folder_path(&tmp, &tmp).unwrap();
        assert_eq!(got, tmp.canonicalize().unwrap());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn rejects_path_outside_base() {
        let tmp = std::env::temp_dir().join(format!("void-open-test-out-{}", std::process::id()));
        let base = tmp.join("data");
        let outside = tmp.join("other");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        assert!(resolve_open_folder_path(&base, &outside).is_err());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn rejects_traversal_attempt() {
        let tmp = std::env::temp_dir().join(format!("void-open-test-trav-{}", std::process::id()));
        let base = tmp.join("data").join("sub");
        std::fs::create_dir_all(&base).unwrap();
        let escape = base.join("..").join("..").join("other");
        std::fs::create_dir_all(&escape).unwrap();
        assert!(resolve_open_folder_path(&base, &escape).is_err());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn creates_missing_folder_and_contains_it() {
        let tmp =
            std::env::temp_dir().join(format!("void-open-test-create-{}", std::process::id()));
        let base = tmp.join("data");
        let missing = base.join("logs").join("game");
        let got = resolve_open_folder_path(&base, &missing).unwrap();
        assert!(got.is_dir());
        assert!(got.starts_with(base.canonicalize().unwrap()));
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn does_not_create_missing_folder_outside_base() {
        let tmp =
            std::env::temp_dir().join(format!("void-open-test-out-create-{}", std::process::id()));
        let base = tmp.join("data");
        std::fs::create_dir_all(&base).unwrap();
        let outside = tmp.join("outside").join("nested");
        assert!(resolve_open_folder_path(&base, &outside).is_err());
        assert!(
            !outside.exists(),
            "a rejected open_folder call must not create outside directories"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }
}

#[cfg(test)]
mod ssrf_tests {
    use super::{is_iana_allocated_global_unicast, is_public_ip};
    use std::net::IpAddr;

    fn v4(a: u8, b: u8, c: u8, d: u8) -> IpAddr {
        IpAddr::V4(std::net::Ipv4Addr::new(a, b, c, d))
    }
    fn v6(s: &str) -> IpAddr {
        s.parse().unwrap()
    }
    fn v6_addr(s: &str) -> std::net::Ipv6Addr {
        s.parse().unwrap()
    }

    // ==================== IPv4 addresses ====================

    #[test]
    fn public_ipv4_is_public() {
        assert!(is_public_ip(v4(8, 8, 8, 8)));
        assert!(is_public_ip(v4(93, 184, 216, 34)));
        assert!(is_public_ip(v4(1, 1, 1, 1)));
        // Globally reachable special-purpose allocations are still public.
        assert!(is_public_ip(v4(192, 31, 196, 1)));
        assert!(is_public_ip(v4(192, 52, 193, 1)));
        assert!(is_public_ip(v4(192, 175, 48, 1)));
    }

    #[test]
    fn ipv4_loopback_is_private() {
        assert!(!is_public_ip(v4(127, 0, 0, 1)));
        assert!(!is_public_ip(v4(127, 255, 255, 254)));
        assert!(!is_public_ip(v4(127, 1, 2, 3)));
    }

    #[test]
    fn private_ipv4_ranges_are_private() {
        // 10/8, 172.16/12, 192.168/16
        assert!(!is_public_ip(v4(10, 0, 0, 1)));
        assert!(!is_public_ip(v4(10, 255, 255, 255)));
        assert!(!is_public_ip(v4(172, 16, 0, 1)));
        assert!(!is_public_ip(v4(172, 31, 255, 255)));
        // 172.32.0.0 is OUTSIDE RFC1918's 172.16/12 range (that covers only
        // 172.16.0.0-172.31.255.255), so it is not private — must stay public.
        assert!(is_public_ip(v4(172, 32, 0, 1)));
        assert!(!is_public_ip(v4(192, 168, 0, 1)));
        assert!(!is_public_ip(v4(192, 168, 255, 255)));
    }

    #[test]
    fn link_local_ipv4_is_private() {
        assert!(!is_public_ip(v4(169, 254, 0, 1)));
        assert!(!is_public_ip(v4(169, 254, 169, 254)));
    }

    #[test]
    fn unspecified_broadcast_multicast_are_private() {
        assert!(!is_public_ip(v4(0, 0, 0, 0)));
        assert!(!is_public_ip(v4(255, 255, 255, 255)));
        assert!(!is_public_ip(v4(224, 0, 0, 1)));
    }

    #[test]
    fn reserved_ipv4_ranges_are_private() {
        // Documentation 192.0.2.0/24, 198.51.100.0/24, 203.0.113.0/24
        assert!(!is_public_ip(v4(192, 0, 2, 1)));
        assert!(!is_public_ip(v4(198, 51, 100, 5)));
        assert!(!is_public_ip(v4(203, 0, 113, 7)));
        // Benchmarking 198.18.0.0/15
        assert!(!is_public_ip(v4(198, 18, 0, 1)));
        assert!(!is_public_ip(v4(198, 19, 255, 255)));
        // 240.0.0.0/4 reserved
        assert!(!is_public_ip(v4(240, 0, 0, 1)));
        assert!(!is_public_ip(v4(250, 0, 0, 1)));
    }

    #[test]
    fn ipv4_198_legacy_slash_24_guard_and_public_boundaries() {
        // Only the historical 198.0.0.0/24 guard remains blocked. The rest
        // of 198.0.0.0/16 is ordinary public space outside specific IANA
        // ranges such as 198.18.0.0/15 and 198.51.100.0/24.
        assert!(is_public_ip(v4(197, 255, 255, 255)));
        assert!(!is_public_ip(v4(198, 0, 0, 0)));
        assert!(!is_public_ip(v4(198, 0, 0, 1)));
        assert!(!is_public_ip(v4(198, 0, 0, 255)));
        assert!(is_public_ip(v4(198, 0, 1, 0)));
        assert!(is_public_ip(v4(198, 0, 1, 1)));
        assert!(is_public_ip(v4(198, 1, 0, 0)));
        assert!(is_public_ip(v4(198, 1, 0, 1)));
        assert!(is_public_ip(v4(198, 0, 255, 255)));
        // Neighbouring public and documented/benchmarking blocks stay correct.
        assert!(is_public_ip(v4(198, 17, 255, 255)));
        assert!(!is_public_ip(v4(198, 18, 0, 0)));
        assert!(!is_public_ip(v4(198, 51, 100, 0)));
    }

    #[test]
    fn ipv4_this_network_and_shared_space_are_private() {
        // 0.0.0.0/8 "this network"
        assert!(!is_public_ip(v4(0, 0, 0, 0)));
        assert!(!is_public_ip(v4(0, 1, 2, 3)));
        assert!(!is_public_ip(v4(0, 255, 255, 255)));
        assert!(is_public_ip(v4(1, 0, 0, 0)));

        // 100.64.0.0/10 shared address space
        assert!(is_public_ip(v4(100, 63, 255, 255)));
        assert!(!is_public_ip(v4(100, 64, 0, 0)));
        assert!(!is_public_ip(v4(100, 64, 0, 1)));
        assert!(!is_public_ip(v4(100, 100, 100, 100)));
        assert!(!is_public_ip(v4(100, 127, 255, 254)));
        assert!(!is_public_ip(v4(100, 127, 255, 255)));
        assert!(is_public_ip(v4(100, 128, 0, 0)));
        assert!(is_public_ip(v4(100, 128, 0, 1)));
    }

    #[test]
    fn ipv4_deprecated_relay_and_conservative_ietf_block() {
        // 192.88.99.0/24 deprecated 6to4 relay anycast (incl. .2/32)
        assert!(is_public_ip(v4(192, 88, 98, 255)));
        assert!(!is_public_ip(v4(192, 88, 99, 0)));
        assert!(!is_public_ip(v4(192, 88, 99, 2)));
        assert!(!is_public_ip(v4(192, 88, 99, 255)));
        assert!(is_public_ip(v4(192, 88, 100, 0)));

        // 192.0.0.0/24 stays blocked as a whole. IANA gives .9/.10 a more
        // specific globally reachable role, but the existing SSRF policy is
        // deliberately stricter for this protocol-assignment block.
        assert!(is_public_ip(v4(191, 255, 255, 255)));
        assert!(!is_public_ip(v4(192, 0, 0, 0)));
        assert!(!is_public_ip(v4(192, 0, 0, 9)));
        assert!(!is_public_ip(v4(192, 0, 0, 10)));
        assert!(!is_public_ip(v4(192, 0, 0, 170)));
        assert!(!is_public_ip(v4(192, 0, 0, 255)));
        assert!(is_public_ip(v4(192, 0, 1, 0)));
    }

    #[test]
    fn ipv4_documentation_and_benchmarking_boundaries() {
        assert!(is_public_ip(v4(192, 0, 1, 255)));
        assert!(!is_public_ip(v4(192, 0, 2, 0)));
        assert!(!is_public_ip(v4(192, 0, 2, 255)));
        assert!(is_public_ip(v4(192, 0, 3, 0)));

        assert!(is_public_ip(v4(198, 17, 255, 255)));
        assert!(!is_public_ip(v4(198, 18, 0, 0)));
        assert!(!is_public_ip(v4(198, 19, 255, 255)));
        assert!(is_public_ip(v4(198, 20, 0, 0)));

        assert!(is_public_ip(v4(198, 51, 99, 255)));
        assert!(!is_public_ip(v4(198, 51, 100, 0)));
        assert!(!is_public_ip(v4(198, 51, 100, 255)));
        assert!(is_public_ip(v4(198, 51, 101, 0)));

        assert!(is_public_ip(v4(203, 0, 112, 255)));
        assert!(!is_public_ip(v4(203, 0, 113, 0)));
        assert!(!is_public_ip(v4(203, 0, 113, 255)));
        assert!(is_public_ip(v4(203, 0, 114, 0)));

        // 239/8 is multicast, so the first ordinary public predecessor of
        // 240.0.0.0/4 does not exist.
        assert!(!is_public_ip(v4(239, 255, 255, 255)));
        assert!(!is_public_ip(v4(240, 0, 0, 0)));
        assert!(!is_public_ip(v4(255, 255, 255, 255)));
    }

    // ==================== IPv6 addresses ====================

    #[test]
    fn ipv6_loopback_is_private() {
        assert!(!is_public_ip(v6("::1")));
    }

    #[test]
    fn ipv6_unique_local_is_private() {
        assert!(!is_public_ip(v6("fc00::1")));
        assert!(!is_public_ip(v6("fd12:3456:789a::1")));
    }

    #[test]
    fn ipv6_link_local_is_private() {
        assert!(!is_public_ip(v6("fe80::1")));
        assert!(!is_public_ip(v6("fe80::a:b:c:d")));
    }

    #[test]
    fn ipv6_unspecified_multicast_are_private() {
        assert!(!is_public_ip(v6("::")));
        assert!(!is_public_ip(v6("ff02::1")));
    }

    #[test]
    fn ipv6_documentation_and_teredo_are_private() {
        assert!(!is_public_ip(v6("2001:db8::1")));
        assert!(!is_public_ip(v6("2001:db8:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(is_public_ip(v6("2001:db7:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(is_public_ip(v6("2001:db9::1")));
        // Teredo 2001::/32 relays reachable private addresses
        assert!(!is_public_ip(v6("2001:0000:4136:e378:8000:63bf:3fff:fdd2")));
    }

    #[test]
    fn public_ipv6_is_public() {
        assert!(is_public_ip(v6("2606:4700:4700::64"))); // Cloudflare
        assert!(is_public_ip(v6("2606:4700:4700::1111"))); // Cloudflare DNS
        assert!(is_public_ip(v6("2a00:1450:4001:812::200e"))); // Google
        assert!(is_public_ip(v6("2001:4860:4860::8888")));
        // AS112 is a globally reachable special-purpose allocation.
        assert!(is_public_ip(v6("2620:4f:8000::1")));
    }

    #[test]
    fn ipv6_outside_global_unicast_is_refused() {
        // Outside `2000::/3`, even when no special-purpose entry matches.
        // `::1` is additionally an IPv4-compatible form handled earlier.
        assert!(!is_public_ip(v6("::1")));
        assert!(!is_public_ip(v6("1::1")));
        assert!(!is_public_ip(v6("1000::1")));
        assert!(!is_public_ip(v6("1fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(!is_public_ip(v6("4000::1")));
        assert!(!is_public_ip(v6("5fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(!is_public_ip(v6("6000::1")));
        assert!(!is_public_ip(v6("5f00::1")));
        assert!(!is_public_ip(v6("fe00::1")));
        assert!(!is_public_ip(v6("fec0::1")));

        // Global Unicast membership alone is not sufficient: IANA-unallocated
        // space inside 2000::/3 is reserved for future allocation.
        assert!(!is_public_ip(v6("2000::1")));
        assert!(!is_public_ip(v6("2000:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(!is_public_ip(v6("3ffe::1")));
        assert!(!is_public_ip(v6("3fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
    }

    #[test]
    fn ipv6_iana_allocated_range_is_required() {
        // IANA RESERVED rows and gaps between ALLOCATED rows.
        for rejected in [
            "2d00::1",
            "2e00::1",
            "3000::1",
            "3e00::1",
            "3f00::1",
            "2000::1",
            "2000:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
            "3ffe::1",
            "3ffe:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
            "3fff::1",
            "3fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
            "2001:1000::1", // between 2001:e00::/23 and 2001:1200::/23
            "2001:4e00::1", // between 2001:4c00::/23 and 2001:5000::/20
            "2003:4000::1", // after 2003::/18
            "2610:200::1",  // after 2610::/23, before 2620::/23
            "2a20::1",      // after 2a10::/12
            "2c10::1",      // after 2c00::/12
        ] {
            assert!(
                !is_public_ip(v6(rejected)),
                "{rejected} must not be treated as public"
            );
        }

        // Representative addresses from real ALLOCATED rows that also pass
        // the special-purpose denylist.
        for allowed in [
            "2001:200::1",
            "2001:400::1",
            "2001:600::1",
            "2001:800::1",
            "2003::1",
            "2400::1",
            "2410::1",
            "2600::1",
            "2610::1",
            "2620::1",
            "2630::1",
            "2800::1",
            "2a00::1",
            "2a10::1",
            "2c00::1",
        ] {
            assert!(
                is_public_ip(v6(allowed)),
                "{allowed} must be treated as public"
            );
        }

        // ALLOCATED rows that the existing denylist still refuses.
        assert!(!is_public_ip(v6("2001::1"))); // 2001::/23
        assert!(!is_public_ip(v6("2001:db8::1"))); // documentation in 2001:c00::/23
        assert!(!is_public_ip(v6("2002::1"))); // 6to4

        // AS112 is an IANA special-purpose allocation and stays allowed.
        assert!(is_public_ip(v6("2620:4f:8000::1")));
    }

    #[test]
    fn iana_allocated_global_unicast_matches_registry() {
        // One representative address for every ALLOCATED row in the
        // 2025-10-10 IANA CSV (36 rows, including 2001::/23 and 2002::/16).
        for allowed in [
            "2001::1",
            "2001:200::1",
            "2001:400::1",
            "2001:600::1",
            "2001:800::1",
            "2001:c00::1",
            "2001:e00::1",
            "2001:1200::1",
            "2001:1400::1",
            "2001:1800::1",
            "2001:1a00::1",
            "2001:1c00::1",
            "2001:2000::1",
            "2001:4000::1",
            "2001:4200::1",
            "2001:4400::1",
            "2001:4600::1",
            "2001:4800::1",
            "2001:4a00::1",
            "2001:4c00::1",
            "2001:5000::1",
            "2001:8000::1",
            "2001:a000::1",
            "2001:b000::1",
            "2002::1",
            "2003::1",
            "2400::1",
            "2410::1",
            "2600::1",
            "2610::1",
            "2620::1",
            "2630::1",
            "2800::1",
            "2a00::1",
            "2a10::1",
            "2c00::1",
        ] {
            assert!(
                is_iana_allocated_global_unicast(&v6_addr(allowed)),
                "{allowed} must match an IANA ALLOCATED prefix"
            );
        }

        // RESERVED rows and unlisted space are not allocated.
        for rejected in [
            "2000::1",
            "2000:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
            "2001:1000::1",
            "2001:4e00::1",
            "2003:4000::1",
            "23ff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
            "2610:200::1",
            "2640::1",
            "2810::1",
            "2a20::1",
            "2c10::1",
            "2d00::1",
            "2e00::1",
            "3000::1",
            "3800::1",
            "3c00::1",
            "3e00::1",
            "3f00::1",
            "3f80::1",
            "3fc0::1",
            "3fe0::1",
            "3ff0::1",
            "3ff8::1",
            "3ffc::1",
            "3ffe::1",
            "3fff::1",
            "3fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
        ] {
            assert!(
                !is_iana_allocated_global_unicast(&v6_addr(rejected)),
                "{rejected} must not match an IANA ALLOCATED prefix"
            );
        }

        // The narrow special-purpose exception is documented separately.
        assert!(is_iana_allocated_global_unicast(&v6_addr(
            "2620:4f:8000::1"
        )));
    }

    #[test]
    fn iana_allocated_prefix_boundaries_are_exact() {
        // (first, last, before, after, before_allocated, after_allocated).
        // Neighbours are checked against the whole table: a neighbour may
        // belong to another ALLOCATED row.
        for (first, last, before, after, before_allocated, after_allocated) in [
            (
                "2001:200::",
                "2001:3ff:ffff:ffff:ffff:ffff:ffff:ffff",
                "2001:1ff:ffff:ffff:ffff:ffff:ffff:ffff",
                "2001:400::",
                true,
                true,
            ),
            (
                "2003::",
                "2003:3fff:ffff:ffff:ffff:ffff:ffff:ffff",
                "2002:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                "2003:4000::",
                true,
                false,
            ),
            (
                "2400::",
                "240f:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                "23ff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                "2410::",
                false,
                true,
            ),
            (
                "2610::",
                "2610:1ff:ffff:ffff:ffff:ffff:ffff:ffff",
                "260f:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                "2610:200::",
                true,
                false,
            ),
            (
                "2a10::",
                "2a1f:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                "2a0f:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                "2a20::",
                true,
                false,
            ),
            (
                "2c00::",
                "2c0f:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                "2bff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                "2c10::",
                false,
                false,
            ),
        ] {
            assert!(
                is_iana_allocated_global_unicast(&v6_addr(first)),
                "{first} is the first address of an ALLOCATED prefix"
            );
            assert!(
                is_iana_allocated_global_unicast(&v6_addr(last)),
                "{last} is the last address of an ALLOCATED prefix"
            );
            assert_eq!(
                is_iana_allocated_global_unicast(&v6_addr(before)),
                before_allocated,
                "{before} allocation status"
            );
            assert_eq!(
                is_iana_allocated_global_unicast(&v6_addr(after)),
                after_allocated,
                "{after} allocation status"
            );
        }
    }

    #[test]
    fn ipv6_translation_prefixes_follow_ipv4_policy() {
        // Well-known NAT64 prefix carries an IPv4 destination. Private,
        // loopback and reserved IPv4 must not become public via NAT64.
        assert!(!is_public_ip(v6("64:ff9b::"))); // 0.0.0.0
        assert!(!is_public_ip(v6("64:ff9b::a9fe:a9fe"))); // 169.254.169.254
        assert!(!is_public_ip(v6("64:ff9b::7f00:1"))); // 127.0.0.1
        assert!(!is_public_ip(v6("64:ff9b::c0a8:101"))); // 192.168.1.1
        assert!(!is_public_ip(v6("64:ff9b::6440:1"))); // 100.64.0.1
        assert!(!is_public_ip(v6("64:ff9b::ffff:ffff"))); // 255.255.255.255
        assert!(is_public_ip(v6("64:ff9b::808:808"))); // 8.8.8.8

        // Local-use and the rest of the translation /32 are refused.
        assert!(!is_public_ip(v6("64:ff9b:1::1")));
        assert!(!is_public_ip(v6("64:ff9b:1:ffff:ffff:ffff:ffff:ffff")));
        assert!(!is_public_ip(v6("64:ff9b:0:1::1")));
        assert!(!is_public_ip(v6("64:ff9b:2::1")));
        // Not the well-known translation space and outside Global Unicast.
        assert!(!is_public_ip(v6("64:ff9a:ffff:ffff:ffff:ffff:ffff:ffff")));
    }

    #[test]
    fn ipv6_discard_and_dummy_prefixes_are_private() {
        assert!(!is_public_ip(v6("100::1")));
        assert!(!is_public_ip(v6("100::ffff:ffff:ffff:ffff")));
        assert!(!is_public_ip(v6("100:0:0:1::1")));
        assert!(!is_public_ip(v6("100:0:0:1:ffff:ffff:ffff:ffff")));
        // 100:0:0:2::/64 is not the discard or dummy prefix, but it is
        // outside Global Unicast and is still refused.
        assert!(!is_public_ip(v6("100:0:0:2::1")));
    }

    #[test]
    fn ipv6_ietf_protocol_assignments_are_private() {
        // The whole 2001::/23 is conservatively refused, including the
        // specific globally reachable protocol/anycast exceptions.
        assert!(!is_public_ip(v6("2001::1")));
        assert!(!is_public_ip(v6("2001:1::1")));
        assert!(!is_public_ip(v6("2001:1::2")));
        assert!(!is_public_ip(v6("2001:1::3")));
        assert!(!is_public_ip(v6("2001:2::1")));
        assert!(!is_public_ip(v6("2001:3::1")));
        assert!(!is_public_ip(v6("2001:4:112::1")));
        assert!(!is_public_ip(v6("2001:10::1")));
        assert!(!is_public_ip(v6("2001:20::1")));
        assert!(!is_public_ip(v6("2001:30::1")));
        assert!(!is_public_ip(v6("2001:db8::1")));
        assert!(!is_public_ip(v6("2001::1")));
        assert!(!is_public_ip(v6("2001:1ff:ffff:ffff:ffff:ffff:ffff:ffff")));
        // Outside the /23 but not allocated by IANA.
        assert!(!is_public_ip(v6("2000:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(is_public_ip(v6("2001:200::1")));
        assert!(is_public_ip(v6("2001:4860:4860::8888")));
    }

    #[test]
    fn ipv6_6to4_is_refused() {
        assert!(!is_public_ip(v6("2002::1")));
        assert!(!is_public_ip(v6("2002:c0a8:0101::1")));
        assert!(!is_public_ip(v6("2002:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
        // 2001:ffff is not 6to4 but is outside every IANA allocation;
        // 2003:: is inside the ALLOCATED 2003::/18 block.
        assert!(!is_public_ip(v6("2001:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(is_public_ip(v6("2003::1")));
    }

    #[test]
    fn ipv6_documentation_and_srv6_sid_boundaries() {
        // 3ffe::/16 is RESERVED and 3fff::/20 is documentation.
        assert!(!is_public_ip(v6("3ffe:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(!is_public_ip(v6("3fff::1")));
        assert!(!is_public_ip(v6("3fff:0fff:ffff:ffff:ffff:ffff:ffff:ffff")));
        // Outside the documentation /20 but still unallocated in the IANA table.
        assert!(!is_public_ip(v6("3fff:1000::1")));

        // 5f00::/16 is a special-purpose SRv6 block. Its neighbours are
        // outside Global Unicast and are refused by the positive range check.
        assert!(!is_public_ip(v6("5eff:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(!is_public_ip(v6("5f00::1")));
        assert!(!is_public_ip(v6("5f00:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(!is_public_ip(v6("5f01::1")));
    }

    // ==================== IPv4-mapped / IPv4-compatible IPv6 ====================

    #[test]
    fn ipv4_mapped_loopback_is_private() {
        assert!(!is_public_ip(v6("::ffff:127.0.0.1")));
        assert!(!is_public_ip(v6("::ffff:7f00:0001")));
    }

    #[test]
    fn ipv4_mapped_private_is_private() {
        assert!(!is_public_ip(v6("::ffff:192.168.1.1")));
        assert!(!is_public_ip(v6("::ffff:c0a8:0101")));
        assert!(!is_public_ip(v6("::ffff:10.0.0.1")));
        assert!(!is_public_ip(v6("::ffff:0a00:0001")));
        assert!(!is_public_ip(v6("::ffff:100.64.0.1")));
        assert!(!is_public_ip(v6("::ffff:0.1.2.3")));
    }

    #[test]
    fn ipv4_mapped_public_is_public() {
        assert!(is_public_ip(v6("::ffff:8.8.8.8")));
        assert!(is_public_ip(v6("::ffff:0808:0808")));
    }

    #[test]
    fn ipv4_compatible_loopback_is_private() {
        // Legacy ::a.b.c.d form — no v4-mapped prefix, but the embedded
        // IPv4 is a loopback / private address.
        assert!(!is_public_ip(v6("::127.0.0.1")));
        assert!(!is_public_ip(v6("::192.168.0.1")));
        assert!(!is_public_ip(v6("::100.64.0.1")));
        assert!(!is_public_ip(v6("::ffff:0:127.0.0.1")));
        // Only the exact ::/96 IPv4-compatible form embeds IPv4. A low
        // 32-bit pattern in the wider ::/64 must not be mistaken for it.
        assert!(!is_public_ip(v6("::1:2:3:4")));
        assert!(is_public_ip(v6("::8.8.8.8")));
    }
}

/// Real Rust backend command tests (no JS IPC mock involved). Frontend unit
/// tests and the E2E IPC bridge simulate `cmd_fetch_page_asset` responses to
/// exercise the Markdown UI contract; these tests execute the actual command
/// validation path before any network request is made.
#[cfg(test)]
mod page_asset_backend_tests {
    use super::cmd_fetch_page_asset;

    #[tokio::test]
    async fn rejects_non_https_and_private_ip_literals_before_network() {
        for url in [
            "http://example.com/image.png",
            "file:///C:/Windows/win.ini",
            "https:///missing-host.png",
            "https://127.0.0.1/image.png",
            "https://[::1]/image.png",
            "https://10.0.0.1/image.png",
            "https://192.168.1.1/image.png",
            "https://169.254.169.254/latest/meta-data",
            "https://198.18.0.1/benchmark.png",
            "https://[2001:db8::1]/doc.png",
        ] {
            let result = cmd_fetch_page_asset(url.to_string()).await;
            assert!(result.is_err(), "real backend must reject {url}");
        }
    }
}
