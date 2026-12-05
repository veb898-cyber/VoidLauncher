use crate::error::Result;
use serde::{Deserialize, Serialize};

const BASE_URL: &str = "https://api.modrinth.com/v2";

/// Test builds may point all provider calls at the loopback fixture server.
fn base_url() -> &'static str {
    static BASE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BASE.get_or_init(|| {
        #[cfg(feature = "e2e")]
        if let Ok(base) = std::env::var("VOIDLAUNCHER_E2E_MODRINTH_API") {
            let base = base.trim().trim_end_matches('/');
            if !base.is_empty() {
                return base.to_string();
            }
        }
        BASE_URL.to_string()
    })
    .as_str()
}
const USER_AGENT: &str = concat!(
    "VoidLauncher/",
    env!("CARGO_PKG_VERSION"),
    " (github.com/voidlauncher)"
);

/// Modrinth ids/slugs are safe path components. Rejecting anything else keeps
/// a frontend-supplied id from changing the API path or adding a query string.
fn validate_id(value: &str, label: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(crate::error::LauncherError::Download(format!(
            "Invalid Modrinth {label}"
        )));
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModrinthSearchResult {
    pub slug: String,
    pub title: String,
    pub description: String,
    pub project_id: String,
    pub author: String,
    pub downloads: u64,
    pub icon_url: Option<String>,
    pub categories: Vec<String>,
    pub versions: Vec<String>,
    pub project_type: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModrinthSearchResponse {
    pub hits: Vec<ModrinthSearchResult>,
    pub offset: u32,
    pub limit: u32,
    pub total_hits: u64,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModrinthProject {
    pub slug: String,
    pub title: String,
    pub description: String,
    pub body: Option<String>,
    pub id: String,
    pub downloads: u64,
    pub icon_url: Option<String>,
    pub categories: Vec<String>,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub versions: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModrinthVersion {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub files: Vec<ModrinthFile>,
    pub dependencies: Vec<ModrinthDependency>,
    pub date_published: String,
    pub downloads: u64,
    pub version_type: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModrinthFile {
    pub hashes: std::collections::HashMap<String, String>,
    pub url: String,
    pub filename: String,
    pub primary: bool,
    pub size: u64,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModrinthDependency {
    pub version_id: Option<String>,
    pub project_id: Option<String>,
    pub file_name: Option<String>,
    pub dependency_type: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModrinthVersionResponse {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub files: Vec<ModrinthFile>,
    pub dependencies: Vec<ModrinthDependency>,
    /// ISO-8601 publication date. Used to reject older versions when checking
    /// for modpack updates; `default` keeps older cached payloads parseable.
    #[serde(default)]
    pub date_published: String,
    /// `"release"` / `"beta"` / `"alpha"`. `default` keeps older cached
    /// payloads parseable; an empty value is treated as an unknown channel.
    #[serde(default)]
    pub version_type: String,
}

async fn api_get<T: serde::de::DeserializeOwned>(url: &str) -> Result<T> {
    crate::download::ensure_proxy_resolved().await;
    let client = crate::download::global_http_client()?;
    let response = crate::download::get_with_retry(
        client
            .get(url)
            .header("User-Agent", USER_AGENT)
            .timeout(std::time::Duration::from_secs(15)),
        "Modrinth",
        4,
        &[500, 1000, 2000],
    )
    .await?;

    let text = response
        .text()
        .await
        .map_err(crate::error::LauncherError::Network)?;
    serde_json::from_str::<T>(&text).map_err(|e| {
        crate::error::LauncherError::Download(format!(
            "Failed to decode Modrinth response: {}. Body preview: {}",
            e,
            text.chars().take(500).collect::<String>()
        ))
    })
}

pub async fn search_mods(
    query: &str,
    project_type: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    index: Option<&str>,
    offset: u32,
    limit: u32,
) -> Result<ModrinthSearchResponse> {
    let mut facets = vec![format!(r#"["project_type:{}"]"#, project_type)];

    if let Some(v) = mc_version {
        facets.push(format!(r#"["versions:{}"]"#, v));
    }
    if project_type == "mod" {
        if let Some(l) = loader {
            if l.to_lowercase() != "vanilla" && !l.is_empty() {
                facets.push(format!(r#"["categories:{}"]"#, l.to_lowercase()));
            }
        }
    }

    let facets_str = format!("[{}]", facets.join(","));
    let index_str = index.unwrap_or("relevance");
    let url = format!(
        "{}/search?query={}&facets={}&index={}&limit={}&offset={}",
        base_url(),
        urlencoding::encode(query),
        urlencoding::encode(&facets_str),
        index_str,
        limit,
        offset
    );

    api_get(&url).await
}

pub async fn get_project(id: &str) -> Result<ModrinthProject> {
    validate_id(id, "project id")?;
    let url = format!("{}/project/{}", base_url(), id);
    api_get(&url).await
}

/// Bulk project lookup used to resolve installed mod titles. The ids query is
/// a JSON array; batching keeps the request URL short enough for large packs.
pub async fn get_projects_by_ids(ids: &[String]) -> Result<Vec<ModrinthProject>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let json = serde_json::to_string(ids).map_err(|e| {
        crate::error::LauncherError::Download(format!("Failed to encode project ids: {}", e))
    })?;
    let url = format!("{}/projects?ids={}", base_url(), urlencoding::encode(&json));
    api_get(&url).await
}

pub async fn get_versions(
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
) -> Result<Vec<ModrinthVersion>> {
    validate_id(project_id, "project id")?;
    let mut params = Vec::new();
    if let Some(v) = mc_version {
        params.push(format!(
            "game_versions={}",
            urlencoding::encode(&format!(r#"["{}"]"#, v))
        ));
    }
    if let Some(l) = loader {
        params.push(format!(
            "loaders={}",
            urlencoding::encode(&format!(r#"["{}"]"#, l.to_lowercase()))
        ));
    }

    let query = if params.is_empty() {
        String::new()
    } else {
        format!("?{}", params.join("&"))
    };

    let url = format!("{}/project/{}/version{}", base_url(), project_id, query);
    api_get(&url).await
}

pub async fn get_version_by_id(version_id: &str) -> Result<ModrinthVersionResponse> {
    validate_id(version_id, "version id")?;
    let url = format!("{}/version/{}", base_url(), version_id);
    api_get(&url).await
}

/// Look up a version by file hash using Modrinth's /version_file/{hash} endpoint.
pub async fn get_version_by_hash(hash: &str, algorithm: &str) -> Result<ModrinthVersionResponse> {
    let url = format!(
        "{}/version_file/{}?algorithm={}",
        base_url(),
        hash,
        algorithm
    );
    api_get(&url).await
}

/// Get all versions for a Modrinth project.
pub async fn get_project_versions(project_id: &str) -> Result<Vec<ModrinthVersionResponse>> {
    validate_id(project_id, "project id")?;
    let url = format!("{}/project/{}/version", base_url(), project_id);
    api_get(&url).await
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VersionFilesUpdateRequest {
    pub hashes: Vec<String>,
    pub algorithm: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loaders: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game_versions: Option<Vec<String>>,
}

/// Check for updates by sending file hashes to Modrinth's /version_files/update endpoint.
/// Returns a map from hash to the latest version (or null if already up-to-date).
pub async fn check_version_updates(
    hashes: Vec<String>,
    algorithm: &str,
    loaders: Option<Vec<String>>,
    game_versions: Option<Vec<String>>,
) -> Result<std::collections::HashMap<String, Option<ModrinthVersion>>> {
    let client = crate::download::global_http_client()?;
    let body = VersionFilesUpdateRequest {
        hashes,
        algorithm: algorithm.to_string(),
        loaders,
        game_versions,
    };
    let response = crate::download::send_with_fallback(
        client
            .post(format!("{}/version_files/update", base_url()))
            .header("User-Agent", USER_AGENT)
            .json(&body),
    )
    .await?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(crate::error::LauncherError::Download(format!(
            "Modrinth update API error ({}): {}",
            status, text
        )));
    }
    let text = response.text().await.map_err(|e| {
        crate::error::LauncherError::Download(format!("Failed to read update response: {}", e))
    })?;
    serde_json::from_str::<std::collections::HashMap<String, Option<ModrinthVersion>>>(&text)
        .map_err(|e| {
            crate::error::LauncherError::Download(format!(
                "Failed to decode update response: {}. Body preview: {}",
                e,
                text.chars().take(500).collect::<String>()
            ))
        })
}

pub async fn popular_mods(
    project_type: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    index: Option<&str>,
    limit: u32,
    offset: u32,
) -> Result<ModrinthSearchResponse> {
    let mut facets = vec![format!(r#"["project_type:{}"]"#, project_type)];

    if let Some(v) = mc_version {
        facets.push(format!(r#"["versions:{}"]"#, v));
    }
    if project_type == "mod" {
        if let Some(l) = loader {
            if l.to_lowercase() != "vanilla" && !l.is_empty() {
                facets.push(format!(r#"["categories:{}"]"#, l.to_lowercase()));
            }
        }
    }

    let facets_str = format!("[{}]", facets.join(","));
    let index_str = index.unwrap_or("downloads");
    let url = format!(
        "{}/search?query=&facets={}&index={}&limit={}&offset={}",
        base_url(),
        urlencoding::encode(&facets_str),
        index_str,
        limit,
        offset,
    );

    api_get(&url).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_id_accepts_modrinth_ids_and_rejects_path_syntax() {
        assert!(validate_id("project-1_abc", "project id").is_ok());
        for bad in ["", "..", "../project", "project?x=1", "project/child"] {
            assert!(
                validate_id(bad, "project id").is_err(),
                "id must be rejected: {bad:?}"
            );
        }
    }
}
