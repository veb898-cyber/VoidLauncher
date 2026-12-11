//! Read-only security check for the FreeType build shipped with an instance.
//!
//! Minecraft 1.19.3+ (and 26.1+) lists `org.lwjgl:lwjgl-freetype` in its
//! version metadata. We read that exact artifact version from the installed
//! version JSON, map it to the FreeType version bundled by LWJGL (official
//! LWJGL release notes), and compare it with the fixed versions published for
//! known FreeType advisories. If the mapping or the local library file cannot
//! be trusted, the result is `Unknown` — never "safe".

use crate::config::AppConfig;
use crate::instances;
use crate::versions::{Library, LibraryArtifact, VersionInfo};
use serde::Serialize;
use std::path::Path;

/// Fixed releases used by the built-in advisory list. These are deliberately
/// limited to advisories with unambiguous public fixed versions; the report
/// never claims that a version without a match is "safe".
const CVE_2025_27363_FIXED: &[u64] = &[2, 13, 1];

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FreeTypeStatus {
    /// At least one built-in advisory affects the detected version.
    Vulnerable,
    /// No built-in advisory matches; this is not a security guarantee.
    NoKnownAdvisory,
    /// The version, mapping or installed file could not be verified.
    Unknown,
    /// This Minecraft version does not ship the LWJGL FreeType module.
    NotUsed,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AdvisorySeverity {
    High,
    Medium,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AdvisoryConfidence {
    /// The range and fix are backed by a CVE/GHSA record and upstream sources.
    Confirmed,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FreeTypeAdvisory {
    pub id: &'static str,
    /// Library the advisory belongs to. Keeps the catalog honest if the same
    /// checker later covers another native component.
    pub library: &'static str,
    /// Human-readable FreeType versions affected by this advisory. Kept next
    /// to the machine range so the details panel never has to guess or derive
    /// it from the launcher's local version list.
    pub affected_versions: &'static str,
    /// FreeType release that contains the official fix.
    pub fixed_version: &'static str,
    pub severity: AdvisorySeverity,
    pub confidence: AdvisoryConfidence,
    /// Primary advisory first, then supporting upstream records.
    pub sources: &'static [&'static str],
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FreeTypeIntegrity {
    /// The installed JAR(s) match the SHA-1 in the version metadata.
    Verified,
    /// The metadata is known but the JAR has not been downloaded yet.
    NotInstalled,
    /// The local file does not match the publisher's SHA-1.
    Mismatch,
    /// The file could not be read/hashed.
    Error,
    /// The version metadata does not expose a downloadable artifact.
    NotApplicable,
}

#[derive(Debug, Clone, Serialize)]
pub struct FreeTypeSecurityReport {
    pub status: FreeTypeStatus,
    pub freetype_version: Option<String>,
    pub lwjgl_version: Option<String>,
    pub library_name: Option<String>,
    pub integrity: FreeTypeIntegrity,
    pub integrity_detail: Option<String>,
    pub advisories: Vec<FreeTypeAdvisory>,
    /// `update_minecraft_or_avoid_server_packs` / `none`.
    pub recommendation: &'static str,
    pub mapping_source: Option<&'static str>,
    pub source_url: Option<String>,
    pub reason: Option<String>,
}

fn parse_numeric_version(raw: &str) -> Option<Vec<u64>> {
    let mut parts = Vec::new();
    for part in raw.trim().split('.') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        parts.push(part.parse().ok()?);
    }
    if parts.len() < 2 {
        None
    } else {
        Some(parts)
    }
}

fn version_less(left: &[u64], right: &[u64]) -> bool {
    let count = left.len().max(right.len());
    for index in 0..count {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        if a != b {
            return a < b;
        }
    }
    false
}

fn version_in_range(version: &[u64], min: &[u64], max_inclusive: &[u64]) -> bool {
    !version_less(version, min) && !version_less(max_inclusive, version)
}

/// FreeType version bundled by an upstream LWJGL release. Values are taken
/// from the official LWJGL release notes:
///
/// * 3.3.2 added FreeType 2.13.0
/// * 3.3.3 updated to 2.13.2
/// * 3.3.5 updated to 2.13.3 (3.3.4 stayed on 2.13.2)
/// * 3.3.6 inherits 2.13.3 (no FreeType change since 3.3.5)
fn freetype_for_lwjgl(lwjgl: &str) -> Option<&'static str> {
    match lwjgl {
        "3.3.2" => Some("2.13.0"),
        "3.3.3" | "3.3.4" => Some("2.13.2"),
        "3.3.5" | "3.3.6" => Some("2.13.3"),
        _ => None,
    }
}

/// Mojang publishes custom FreeType builds whose artifact version carries the
/// native library version, e.g. `3.4.1-mojang-2.15.0.3`.
fn freetype_for_mojang_artifact(artifact_version: &str) -> Option<String> {
    let (_, suffix) = artifact_version.split_once("-mojang-")?;
    let version = suffix.split('-').next()?.trim();
    parse_numeric_version(version)?;
    Some(version.to_string())
}

fn advisories_for(version: &[u64]) -> Vec<FreeTypeAdvisory> {
    let mut advisories = Vec::new();
    if version_less(version, CVE_2025_27363_FIXED) {
        advisories.push(FreeTypeAdvisory {
            id: "CVE-2025-27363",
            library: "FreeType",
            affected_versions: "2.13.0 and earlier",
            fixed_version: "2.13.1",
            severity: AdvisorySeverity::High,
            confidence: AdvisoryConfidence::Confirmed,
            sources: &[
                "https://www.facebook.com/security/advisories/cve-2025-27363",
                "https://nvd.nist.gov/vuln/detail/CVE-2025-27363",
                "https://www.cisa.gov/known-exploited-vulnerabilities-catalog",
            ],
        });
    }
    // Affected per the advisory: 2.13.2-2.13.3 and 2.14.0-2.14.1;
    // fixed in 2.14.2. Two discrete ranges, not one continuous interval.
    if version_in_range(version, &[2, 13, 2], &[2, 13, 3])
        || version_in_range(version, &[2, 14, 0], &[2, 14, 1])
    {
        advisories.push(FreeTypeAdvisory {
            id: "CVE-2026-23865",
            library: "FreeType",
            affected_versions: "2.13.2–2.13.3 and 2.14.0–2.14.1",
            fixed_version: "2.14.2",
            severity: AdvisorySeverity::Medium,
            confidence: AdvisoryConfidence::Confirmed,
            sources: &[
                "https://github.com/advisories/GHSA-878v-mxg6-vj8f",
                "https://nvd.nist.gov/vuln/detail/CVE-2026-23865",
                "https://www.openwall.com/lists/oss-security/2026/03/03/8",
                "https://gitlab.com/freetype/freetype/-/commit/fc85a255849229c024c8e65f536fe1875d84841c",
            ],
        });
    }
    // Deliberately not in the active catalog:
    // * CVE-2026-50811 is an out-of-bounds read in
    //   FT_Get_Var_Design_Coordinates. No confirmed Minecraft renderer call
    //   path to that API was found, so warning every player would overstate it.
    // * Minecraft2Shell is a build-specific research exploit against a
    //   Minecraft 26.3 native FreeType build, without an official Mojang/CVE
    //   advisory. Its applicability to the supported 1.20.5-1.21.11 / 26.1-26.2
    //   mappings is unconfirmed; only verified advisories belong here.
    advisories
}

fn maven_parts(name: &str) -> Option<(&str, &str, &str, Option<&str>)> {
    let parts: Vec<&str> = name.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    Some((parts[0], parts[1], parts[2], parts.get(3).copied()))
}

struct FreeTypeLibrary {
    version: String,
    base: Option<LibraryArtifact>,
    native: Option<LibraryArtifact>,
    name: String,
}

fn artifact_from_library(library: &Library) -> Option<LibraryArtifact> {
    library
        .downloads
        .as_ref()
        .and_then(|downloads| downloads.artifact.clone())
}

fn native_from_classifiers(library: &Library) -> Option<LibraryArtifact> {
    let classifiers = library
        .downloads
        .as_ref()
        .and_then(|downloads| downloads.classifiers.as_ref())?
        .as_object()?;
    let preferred = match std::env::consts::ARCH {
        "aarch64" => ["natives-windows-arm64", "natives-windows"],
        "x86" => ["natives-windows-x86", "natives-windows"],
        _ => ["natives-windows", "natives-windows-x86"],
    };
    for key in preferred {
        if let Some(value) = classifiers.get(key) {
            if let Ok(artifact) = serde_json::from_value::<LibraryArtifact>(value.clone()) {
                return Some(artifact);
            }
        }
    }
    None
}

fn find_freetype(
    version_info: &VersionInfo,
    loader_libraries: &[crate::modloaders::LoaderLibrary],
) -> Option<FreeTypeLibrary> {
    let mut base = None;
    let mut native = None;
    let mut chosen_version = None;
    let mut chosen_name = None;

    for library in &version_info.libraries {
        let Some((group, artifact, version, classifier)) = maven_parts(&library.name) else {
            continue;
        };
        if group != "org.lwjgl" || artifact != "lwjgl-freetype" {
            continue;
        }
        match classifier {
            None => {
                base = artifact_from_library(library);
                if native.is_none() {
                    native = native_from_classifiers(library);
                }
                chosen_version = Some(version.to_string());
                chosen_name = Some(library.name.clone());
            }
            Some(classifier) if classifier.starts_with("natives-windows") => {
                let wanted = match std::env::consts::ARCH {
                    "aarch64" => "natives-windows-arm64",
                    "x86" => "natives-windows-x86",
                    _ => "natives-windows",
                };
                if classifier == wanted || native.is_none() {
                    native = artifact_from_library(library);
                }
            }
            Some(_) => {}
        }
    }

    // Loader profiles can add libraries; check them too. Their checksum is
    // optional in older profiles, so they are used for the version only when
    // no vanilla artifact exists.
    if chosen_version.is_none() {
        for library in loader_libraries {
            let Some((group, artifact, version, classifier)) = maven_parts(&library.name) else {
                continue;
            };
            if group != "org.lwjgl" || artifact != "lwjgl-freetype" {
                continue;
            }
            if classifier.is_none() {
                chosen_version = Some(version.to_string());
                chosen_name = Some(library.name.clone());
                base = Some(LibraryArtifact {
                    path: library.path.clone(),
                    sha1: library.sha1.clone().unwrap_or_default(),
                    size: library.size.unwrap_or(0),
                    url: library.url.clone(),
                });
                break;
            }
        }
    }

    Some(FreeTypeLibrary {
        version: chosen_version?,
        base,
        native,
        name: chosen_name.unwrap_or_else(|| "org.lwjgl:lwjgl-freetype".to_string()),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtifactState {
    Verified,
    Missing,
    Mismatch,
    Error,
}

fn verify_artifact(
    libraries_dir: &Path,
    artifact: &LibraryArtifact,
) -> (ArtifactState, Option<String>) {
    if artifact.path.trim().is_empty() {
        return (ArtifactState::Error, Some("empty artifact path".into()));
    }
    if crate::download::is_unsafe_archive_path(&artifact.path) {
        return (
            ArtifactState::Error,
            Some(format!("unsafe artifact path: {}", artifact.path)),
        );
    }
    let path = libraries_dir.join(artifact.path.replace('/', std::path::MAIN_SEPARATOR_STR));
    if !path.exists() {
        return (
            ArtifactState::Missing,
            Some(format!("{} is not downloaded yet", artifact.path)),
        );
    }
    if artifact.sha1.trim().is_empty() {
        return (
            ArtifactState::Error,
            Some(format!("{} has no publisher SHA-1", artifact.path)),
        );
    }
    match crate::download::hash_file_sha1(&path) {
        Ok(actual) if actual.eq_ignore_ascii_case(artifact.sha1.trim()) => {
            (ArtifactState::Verified, None)
        }
        Ok(_) => (
            ArtifactState::Mismatch,
            Some(format!(
                "{} does not match the publisher SHA-1",
                artifact.path
            )),
        ),
        Err(error) => (
            ArtifactState::Error,
            Some(format!("{} could not be hashed: {error}", artifact.path)),
        ),
    }
}

fn verify_library(
    libraries_dir: &Path,
    library: &FreeTypeLibrary,
) -> (FreeTypeIntegrity, Option<String>) {
    let mut detail = Vec::new();
    let mut state = ArtifactState::Verified;
    let mut saw_artifact = false;
    for artifact in [library.base.as_ref(), library.native.as_ref()]
        .into_iter()
        .flatten()
    {
        saw_artifact = true;
        let (artifact_state, artifact_detail) = verify_artifact(libraries_dir, artifact);
        match artifact_state {
            ArtifactState::Mismatch => state = ArtifactState::Mismatch,
            ArtifactState::Error if state != ArtifactState::Mismatch => {
                state = ArtifactState::Error
            }
            ArtifactState::Missing if state == ArtifactState::Verified => {
                state = ArtifactState::Missing
            }
            _ => {}
        }
        if let Some(line) = artifact_detail {
            detail.push(line);
        }
    }
    if !saw_artifact {
        return (FreeTypeIntegrity::NotApplicable, None);
    }
    let integrity = match state {
        ArtifactState::Verified => FreeTypeIntegrity::Verified,
        ArtifactState::Missing => FreeTypeIntegrity::NotInstalled,
        ArtifactState::Mismatch => FreeTypeIntegrity::Mismatch,
        ArtifactState::Error => FreeTypeIntegrity::Error,
    };
    (integrity, (!detail.is_empty()).then(|| detail.join("; ")))
}

fn load_local_version_info(versions_dir: &Path, mc_version: &str) -> Option<VersionInfo> {
    if crate::import::check_safe_file_name(mc_version).is_err() {
        return None;
    }
    let path = versions_dir
        .join(mc_version)
        .join(format!("{mc_version}.json"));
    let contents = std::fs::read_to_string(&path).ok()?;
    let info: VersionInfo = serde_json::from_str(&contents).ok()?;
    (info.id == mc_version).then_some(info)
}

fn unknown_report(reason: impl Into<String>) -> FreeTypeSecurityReport {
    FreeTypeSecurityReport {
        status: FreeTypeStatus::Unknown,
        freetype_version: None,
        lwjgl_version: None,
        library_name: None,
        integrity: FreeTypeIntegrity::NotApplicable,
        integrity_detail: None,
        advisories: Vec::new(),
        recommendation: "none",
        mapping_source: None,
        source_url: None,
        reason: Some(reason.into()),
    }
}

/// Inspect the instance's installed version metadata. Never downloads anything
/// and never treats an unverifiable library as safe.
pub fn check_instance_freetype(
    config: &AppConfig,
    instance_name: &str,
) -> Result<FreeTypeSecurityReport, String> {
    let instance = instances::get_instance(&config.instances_dir(), instance_name)
        .map_err(|e| e.to_string())?;
    let Some(version_info) = load_local_version_info(&config.versions_dir(), &instance.mc_version)
    else {
        return Ok(unknown_report(
            "The installed version metadata is missing or unreadable, so the FreeType build cannot be identified.",
        ));
    };
    let loader_libraries = instance
        .loader_profile
        .as_ref()
        .map(|profile| profile.libraries.as_slice())
        .unwrap_or(&[]);
    let Some(library) = find_freetype(&version_info, loader_libraries) else {
        return Ok(FreeTypeSecurityReport {
            status: FreeTypeStatus::NotUsed,
            freetype_version: None,
            lwjgl_version: None,
            library_name: None,
            integrity: FreeTypeIntegrity::NotApplicable,
            integrity_detail: None,
            advisories: Vec::new(),
            recommendation: "none",
            mapping_source: None,
            source_url: None,
            reason: Some(
                "This Minecraft version does not ship the LWJGL FreeType module.".to_string(),
            ),
        });
    };

    let (freetype_version, mapping_source, source_url) =
        if let Some(mojang_version) = freetype_for_mojang_artifact(&library.version) {
            (mojang_version, "mojang_artifact", None)
        } else if let Some(mapped) = freetype_for_lwjgl(&library.version) {
            (
                mapped.to_string(),
                "lwjgl_release_notes",
                Some(format!(
                    "https://github.com/LWJGL/lwjgl3/releases/tag/{}",
                    library.version
                )),
            )
        } else {
            return Ok(FreeTypeSecurityReport {
                status: FreeTypeStatus::Unknown,
                freetype_version: None,
                lwjgl_version: Some(library.version.clone()),
                library_name: Some(library.name.clone()),
                integrity: FreeTypeIntegrity::NotApplicable,
                integrity_detail: None,
                advisories: Vec::new(),
                recommendation: "none",
                mapping_source: None,
                source_url: None,
                reason: Some(format!(
                    "No verified FreeType version mapping exists for LWJGL {}.",
                    library.version
                )),
            });
        };

    let (integrity, integrity_detail) = verify_library(&config.libraries_dir(), &library);
    let Some(version_parts) = parse_numeric_version(&freetype_version) else {
        return Ok(FreeTypeSecurityReport {
            status: FreeTypeStatus::Unknown,
            freetype_version: Some(freetype_version),
            lwjgl_version: Some(library.version),
            library_name: Some(library.name),
            integrity,
            integrity_detail,
            advisories: Vec::new(),
            recommendation: "none",
            mapping_source: Some(mapping_source),
            source_url,
            reason: Some("The mapped FreeType version is not numeric.".to_string()),
        });
    };

    // A local hash mismatch means the file on disk is not the publisher's
    // build; the version string alone cannot be trusted.
    if integrity == FreeTypeIntegrity::Mismatch || integrity == FreeTypeIntegrity::Error {
        return Ok(FreeTypeSecurityReport {
            status: FreeTypeStatus::Unknown,
            freetype_version: Some(freetype_version),
            lwjgl_version: Some(library.version),
            library_name: Some(library.name),
            integrity,
            integrity_detail: integrity_detail.clone(),
            advisories: Vec::new(),
            recommendation: "none",
            mapping_source: Some(mapping_source),
            source_url,
            reason: Some(
                integrity_detail.unwrap_or_else(|| {
                    "The installed FreeType library could not be verified against the publisher metadata."
                        .to_string()
                }),
            ),
        });
    }

    let advisories = advisories_for(&version_parts);
    let status = if advisories.is_empty() {
        FreeTypeStatus::NoKnownAdvisory
    } else {
        FreeTypeStatus::Vulnerable
    };
    Ok(FreeTypeSecurityReport {
        status,
        freetype_version: Some(freetype_version),
        lwjgl_version: Some(library.version),
        library_name: Some(library.name),
        integrity,
        integrity_detail,
        advisories,
        recommendation: if status == FreeTypeStatus::Vulnerable {
            "update_minecraft_or_avoid_server_packs"
        } else {
            "none"
        },
        mapping_source: Some(mapping_source),
        source_url,
        reason: (status == FreeTypeStatus::NoKnownAdvisory).then(|| {
            "No matching advisory is in the launcher's built-in list. This is not a guarantee that the library has no unknown vulnerabilities."
                .to_string()
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version_info_with_freetype(version: &str) -> VersionInfo {
        let json = format!(
            r#"{{
              "id": "1.21.4",
              "type": "release",
              "mainClass": "net.minecraft.client.main.Main",
              "libraries": [
                {{
                  "name": "org.lwjgl:lwjgl-freetype:{version}",
                  "downloads": {{
                    "artifact": {{
                      "path": "org/lwjgl/lwjgl-freetype/{version}/lwjgl-freetype-{version}.jar",
                      "sha1": "base-sha1",
                      "size": 10,
                      "url": "https://example.invalid/base.jar"
                    }}
                  }}
                }},
                {{
                  "name": "org.lwjgl:lwjgl-freetype:{version}:natives-windows",
                  "downloads": {{
                    "artifact": {{
                      "path": "org/lwjgl/lwjgl-freetype/{version}/lwjgl-freetype-{version}-natives-windows.jar",
                      "sha1": "native-sha1",
                      "size": 20,
                      "url": "https://example.invalid/native.jar"
                    }}
                  }}
                }}
              ],
              "downloads": {{
                "client": {{ "sha1": "", "size": 0, "url": "https://example.invalid/client.jar" }}
              }},
              "assetIndex": {{ "id": "1.21.4", "sha1": "", "size": 0, "totalSize": 0, "url": "https://example.invalid/index.json" }},
              "assets": "1.21.4"
            }}"#
        );
        serde_json::from_str(&json).unwrap()
    }

    #[test]
    fn lwjgl_release_notes_mapping_is_explicit() {
        assert_eq!(freetype_for_lwjgl("3.3.2"), Some("2.13.0"));
        assert_eq!(freetype_for_lwjgl("3.3.3"), Some("2.13.2"));
        assert_eq!(freetype_for_lwjgl("3.3.4"), Some("2.13.2"));
        assert_eq!(freetype_for_lwjgl("3.3.5"), Some("2.13.3"));
        assert_eq!(freetype_for_lwjgl("3.3.6"), Some("2.13.3"));
        assert_eq!(freetype_for_lwjgl("3.3.1"), None);
        assert_eq!(freetype_for_lwjgl("9.9.9"), None);
    }

    #[test]
    fn mojang_custom_freetype_artifact_exposes_its_version() {
        assert_eq!(
            freetype_for_mojang_artifact("3.4.1-mojang-2.15.0.3"),
            Some("2.15.0.3".to_string())
        );
        assert_eq!(
            freetype_for_mojang_artifact("3.4.3-mojang-2.15.0"),
            Some("2.15.0".to_string())
        );
        assert_eq!(freetype_for_mojang_artifact("3.3.3"), None);
        assert_eq!(
            freetype_for_mojang_artifact("3.4.1-mojang-not-a-version"),
            None
        );
    }

    #[test]
    fn advisory_ranges_cover_only_the_documented_versions() {
        let ids = |version: &[u64]| {
            advisories_for(version)
                .into_iter()
                .map(|advisory| advisory.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&[2, 13, 0]), vec!["CVE-2025-27363"]);
        assert!(ids(&[2, 13, 1]).is_empty());
        assert_eq!(ids(&[2, 13, 2]), vec!["CVE-2026-23865"]);
        assert_eq!(ids(&[2, 13, 3]), vec!["CVE-2026-23865"]);
        assert_eq!(ids(&[2, 14, 0]), vec!["CVE-2026-23865"]);
        assert_eq!(ids(&[2, 14, 1]), vec!["CVE-2026-23865"]);
        assert!(ids(&[2, 13, 4]).is_empty());
        assert!(ids(&[2, 14, 2]).is_empty());
        assert!(ids(&[2, 15, 0, 3]).is_empty());

        let first = advisories_for(&[2, 13, 0]);
        assert_eq!(first[0].affected_versions, "2.13.0 and earlier");
        let second = advisories_for(&[2, 14, 1]);
        assert_eq!(
            second[0].affected_versions,
            "2.13.2–2.13.3 and 2.14.0–2.14.1"
        );
    }

    #[test]
    fn advisory_catalog_records_provenance_and_confidence() {
        let first = &advisories_for(&[2, 13, 0])[0];
        assert_eq!(first.id, "CVE-2025-27363");
        assert_eq!(first.library, "FreeType");
        assert_eq!(first.severity, AdvisorySeverity::High);
        assert_eq!(first.confidence, AdvisoryConfidence::Confirmed);
        assert!(first
            .sources
            .iter()
            .any(|url| url.contains("CVE-2025-27363")));

        let serialized = serde_json::to_value(first).expect("advisory serializes");
        assert_eq!(serialized["severity"], "high");
        assert_eq!(serialized["confidence"], "confirmed");
        assert_eq!(serialized["library"], "FreeType");

        let second = &advisories_for(&[2, 13, 2])[0];
        assert_eq!(second.id, "CVE-2026-23865");
        assert_eq!(second.severity, AdvisorySeverity::Medium);
        assert_eq!(second.confidence, AdvisoryConfidence::Confirmed);
        assert!(second
            .sources
            .iter()
            .any(|url| url.contains("GHSA-878v-mxg6-vj8f")));
    }

    #[test]
    fn version_metadata_yields_base_and_native_artifacts() {
        let info = version_info_with_freetype("3.3.3");
        let library = find_freetype(&info, &[]).expect("freetype library");
        assert_eq!(library.version, "3.3.3");
        assert_eq!(library.name, "org.lwjgl:lwjgl-freetype:3.3.3");
        assert!(library.base.is_some());
        assert!(library.native.is_some());
    }

    #[test]
    fn integrity_distinguishes_verified_missing_and_mismatch() {
        let dir = std::env::temp_dir().join(format!(
            "vl-freetype-integrity-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let base_rel = "org/lwjgl/freetype/base.jar";
        let native_rel = "org/lwjgl/freetype/native.jar";

        let base = crate::versions::LibraryArtifact {
            path: base_rel.to_string(),
            sha1: String::new(),
            size: 0,
            url: String::new(),
        };
        let native = crate::versions::LibraryArtifact {
            path: native_rel.to_string(),
            sha1: String::new(),
            size: 0,
            url: String::new(),
        };
        let library = FreeTypeLibrary {
            version: "3.3.3".to_string(),
            base: Some(base),
            native: Some(native),
            name: "org.lwjgl:lwjgl-freetype:3.3.3".to_string(),
        };
        let (state, _) = verify_library(&dir, &library);
        assert_eq!(state, FreeTypeIntegrity::NotInstalled);

        let base_path = dir.join(base_rel);
        let native_path = dir.join(native_rel);
        std::fs::create_dir_all(base_path.parent().unwrap()).unwrap();
        std::fs::create_dir_all(native_path.parent().unwrap()).unwrap();
        std::fs::write(&base_path, b"base").unwrap();
        std::fs::write(&native_path, b"native").unwrap();
        let base_hash = crate::download::hash_file_sha1(&base_path).unwrap();
        let native_hash = crate::download::hash_file_sha1(&native_path).unwrap();
        let library = FreeTypeLibrary {
            version: "3.3.3".to_string(),
            base: Some(crate::versions::LibraryArtifact {
                path: base_rel.to_string(),
                sha1: base_hash,
                size: 4,
                url: String::new(),
            }),
            native: Some(crate::versions::LibraryArtifact {
                path: native_rel.to_string(),
                sha1: native_hash,
                size: 6,
                url: String::new(),
            }),
            name: "org.lwjgl:lwjgl-freetype:3.3.3".to_string(),
        };
        assert_eq!(
            verify_library(&dir, &library).0,
            FreeTypeIntegrity::Verified
        );

        std::fs::write(&native_path, b"tampered").unwrap();
        assert_eq!(
            verify_library(&dir, &library).0,
            FreeTypeIntegrity::Mismatch
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
