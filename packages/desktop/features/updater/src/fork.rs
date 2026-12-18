//! Fork prereleases are absent from GitHub's latest-release API. Discover tags via Atom,
//! then build Rune's manifest from the architecture-specific size and SHA256SUMS entries.
use rune_sha::Sha256;
use rune_update::feed::{CheckCtx, Feed, FeedOutcome, StaticJsonFeed, compare_semver};
use rune_update::model::{UpdateError, UpdateErrorKind};

pub const FORK_BUILD: bool =
    matches!(option_env!("OPENCODE_FORK"), Some(v) if matches!(v.as_bytes(), b"1"));
pub const ENABLED: bool = cfg!(target_os = "macos") && FORK_BUILD;
pub const URL: &str = "https://github.com/gkze/opencode/releases.atom";

pub struct Releases;

fn is_not_found(err: &UpdateError) -> bool {
    matches!(
        err.kind(),
        UpdateErrorKind::Io(msg)
            if msg.contains("HTTP status 404") || msg.contains("HTTP status 410")
    )
}

// Rune's built-in GitHub feed uses /latest, which excludes prereleases. Keep Atom
// discovery within the same bounded transport and only accept this fork's tag links.
fn newer_versions(body: &str, current: &str) -> Result<Vec<String>, UpdateError> {
    const ATOM: &str = "http://www.w3.org/2005/Atom";
    const TAG: &str = "https://github.com/gkze/opencode/releases/tag/";
    let doc = roxmltree::Document::parse(body)
        .map_err(|_| UpdateError::format("Invalid GitHub release XML"))?;
    let root = doc.root_element();
    if !root.has_tag_name((ATOM, "feed")) {
        return Err(UpdateError::format("Expected a GitHub Atom feed"));
    }
    let mut versions = Vec::new();
    for entry in root.children().filter(|n| n.has_tag_name((ATOM, "entry"))) {
        let Some(tag) = entry
            .children()
            .filter(|n| n.has_tag_name((ATOM, "link")))
            .filter_map(|n| n.attribute("href"))
            .find_map(|href| href.strip_prefix(TAG))
        else {
            continue;
        };
        let Some(version) = tag.strip_prefix("fork-v") else {
            continue;
        };
        if !version.contains("-gkze.") {
            continue;
        }
        if !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        {
            continue;
        }
        let Some(ordering) = compare_semver(version, current) else {
            continue;
        };
        if ordering.is_gt() {
            versions.push(version.to_owned());
        }
    }
    versions.sort_unstable_by(|a, b| compare_semver(b, a).unwrap_or(std::cmp::Ordering::Equal));
    versions.dedup();
    Ok(versions)
}

impl Feed for Releases {
    fn id(&self) -> &str {
        "gkze-releases"
    }

    fn check(&self, ctx: &CheckCtx<'_>) -> Result<FeedOutcome, UpdateError> {
        let target = ctx.platform.target_key();
        let arch = match target {
            "darwin-aarch64" => "arm64",
            "darwin-x86_64" => "x64",
            _ => return Ok(FeedOutcome::NoTarget),
        };
        let name = format!("opencode-desktop-mac-{arch}.zip");
        let feed = ctx.fetch_manifest_cached(URL, &[])?;
        for version in newer_versions(&feed.body, ctx.current_version)? {
            let base =
                format!("https://github.com/gkze/opencode/releases/download/fork-v{version}");
            // Skip partial, in-progress, or CLI-only releases that lack SHA256SUMS or a size sidecar.
            let sums = match ctx.fetch_manifest_cached(&format!("{base}/SHA256SUMS"), &[]) {
                Ok(resp) => resp,
                Err(err) if is_not_found(&err) => continue,
                Err(err) => return Err(err),
            };
            let digest = |file: &str| {
                sums.body.lines().find_map(|line| {
                    let mut parts = line.split_whitespace();
                    let hash = parts.next()?;
                    let path = parts.next()?;
                    if parts.next().is_some()
                        || hash.len() != 64
                        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return None;
                    }
                    (path.trim_start_matches('*') == file).then_some(hash)
                })
            };
            // Older Electron releases have no Rune size sidecar. Never downgrade to one.
            let size_name = format!("{name}.size");
            let Some(size_hash) = digest(&size_name) else {
                continue;
            };
            let Some(hash) = digest(&name) else {
                continue;
            };
            let size_resp = match ctx.fetch_manifest_cached(&format!("{base}/{size_name}"), &[]) {
                Ok(resp) => resp,
                Err(err) if is_not_found(&err) => continue,
                Err(err) => return Err(err),
            };
            let actual_size_hash =
                rune_sha::hex_lower(&Sha256::digest(size_resp.body.as_bytes()));
            if !actual_size_hash.eq_ignore_ascii_case(size_hash) {
                return Err(UpdateError::verification(format!(
                    "Fork ZIP size checksum mismatch for {size_name}"
                )));
            }
            let size = size_resp
                .body
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or_else(|| UpdateError::format("Invalid fork ZIP size"))?;
            let manifest = serde_json::json!({"version": version, "platforms": {
                (target): {"url": format!("{base}/{name}"), "size": size, "sha256": hash}
            }});
            return StaticJsonFeed::new(URL)
                .with_preferred_targets(vec![target.to_owned()])
                .parse_body(&manifest.to_string(), ctx, false);
        }
        Ok(FeedOutcome::UpToDate)
    }
}
