//! Fork prereleases are absent from GitHub's latest-release API. Discover tags via Atom,
//! then build Rune's manifest from the architecture-specific size and SHA256SUMS entries.
use rune_update::feed::{CheckCtx, Feed, FeedOutcome, StaticJsonFeed, compare_semver};
use rune_update::model::UpdateError;

pub const ENABLED: bool = cfg!(target_os = "macos")
    && matches!(option_env!("OPENCODE_FORK"), Some(v) if matches!(v.as_bytes(), b"1"));
pub const URL: &str = "https://github.com/gkze/opencode/releases.atom";

pub struct Releases;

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
        let tag = entry
            .children()
            .filter(|n| n.has_tag_name((ATOM, "link")))
            .filter_map(|n| n.attribute("href"))
            .find_map(|href| href.strip_prefix(TAG))
            .ok_or_else(|| UpdateError::format("Missing fork release link"))?;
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
            return Err(UpdateError::format("Invalid fork release tag"));
        }
        if compare_semver(version, current)
            .ok_or_else(|| UpdateError::format("Invalid fork release version"))?
            .is_gt()
        {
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
            let sums = ctx.fetch_manifest_cached(&format!("{base}/SHA256SUMS"), &[])?;
            let digest = |file: &str| {
                sums.body.lines().find_map(|line| {
                    let mut parts = line.split_whitespace();
                    let hash = parts.next()?;
                    (parts.next()?.trim_start_matches('*') == file).then_some(hash)
                })
            };
            // Older Electron releases have no Rune size sidecar. Never downgrade to one.
            let size_name = format!("{name}.size");
            if digest(&size_name).is_none() {
                continue;
            }
            let hash =
                digest(&name).ok_or_else(|| UpdateError::format("Missing fork ZIP checksum"))?;
            let size = ctx
                .fetch_manifest_cached(&format!("{base}/{size_name}"), &[])?
                .body
                .trim()
                .parse::<u64>()
                .map_err(|_| UpdateError::format("Invalid fork ZIP size"))?;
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
