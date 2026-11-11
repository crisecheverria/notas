//! In-app updates: check the public releases repo, download the DMG, verify
//! it, and swap the installed app after Notas quits.
//!
//! Everything shells out to tools that ship with macOS (`curl`, `hdiutil`,
//! `ditto`, `codesign`, `spctl`), so there is no extra HTTP or TLS stack.
//! An update is only installed if the new app passes `codesign --verify`,
//! Gatekeeper accepts it, and its Team ID matches the running app's.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail};

const RELEASES_REPO: &str = "crisecheverria/notas-releases";
const DMG_NAME: &str = "Notas.dmg";

/// Version of the running app.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub dmg_url: String,
    pub page_url: String,
}

/// A verified new app, copied out of the DMG and ready to swap in.
#[derive(Debug, Clone)]
pub struct Staged {
    stage_dir: PathBuf,
    app: PathBuf,
}

/// Parses a numeric `1.2.3` version, ignoring a leading `v` and any suffix
/// after `-` or `+`. Missing parts count as zero.
fn parse_version(version: &str) -> Option<[u64; 3]> {
    let core = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let mut parts = [0u64; 3];
    for (i, piece) in core.split('.').enumerate() {
        *parts.get_mut(i)? = piece.parse().ok()?;
    }
    Some(parts)
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

/// Reads GitHub's "latest release" JSON.
pub fn parse_release(json: &str) -> Result<Release> {
    let value: serde_json::Value = serde_json::from_str(json).context("invalid release JSON")?;
    let tag = value["tag_name"]
        .as_str()
        .context("release has no tag_name")?;
    let dmg_url = value["assets"]
        .as_array()
        .and_then(|assets| {
            assets
                .iter()
                .find(|asset| asset["name"].as_str() == Some(DMG_NAME))
        })
        .and_then(|asset| asset["browser_download_url"].as_str())
        .with_context(|| format!("release {tag} has no {DMG_NAME}"))?;
    Ok(Release {
        version: tag.trim_start_matches('v').to_string(),
        notes: value["body"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string(),
        dmg_url: dmg_url.to_string(),
        page_url: value["html_url"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("https://github.com/{RELEASES_REPO}/releases/latest")),
    })
}

fn run(command: &mut Command) -> Result<String> {
    let output = command
        .output()
        .with_context(|| format!("could not run {:?}", command.get_program()))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !output.status.success() {
        bail!(
            "{} failed: {}",
            command.get_program().to_string_lossy(),
            text.trim()
        );
    }
    Ok(text)
}

/// Asks GitHub for the newest release. Returns `None` when already current.
pub fn check() -> Result<Option<Release>> {
    let json = run(Command::new("/usr/bin/curl").args([
        "-fsSL",
        "--max-time",
        "20",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        &format!("User-Agent: Notas/{CURRENT_VERSION}"),
        &format!("https://api.github.com/repos/{RELEASES_REPO}/releases/latest"),
    ]))
    .context("could not reach GitHub")?;
    let release = parse_release(&json)?;
    Ok(is_newer(&release.version, CURRENT_VERSION).then_some(release))
}

/// The `.app` bundle this process runs from, if it is one (a `cargo run`
/// build is not, and cannot be updated in place).
pub fn current_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

fn team_id(app: &Path) -> Option<String> {
    let out = run(Command::new("/usr/bin/codesign")
        .args(["-dv", "--verbose=2"])
        .arg(app))
    .ok()?;
    out.lines()
        .find_map(|line| line.strip_prefix("TeamIdentifier="))
        .map(str::trim)
        .filter(|id| *id != "not set")
        .map(str::to_string)
}

fn can_write_beside(app: &Path) -> bool {
    let Some(parent) = app.parent() else {
        return false;
    };
    let probe = parent.join(format!(".notas-update-probe-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    std::fs::remove_file(probe).ok();
    ok
}

/// Downloads the release DMG, copies the app out and verifies it.
pub fn download(release: &Release) -> Result<Staged> {
    let bundle =
        current_bundle().context("this build is not an app bundle, so it cannot update itself")?;
    if !can_write_beside(&bundle) {
        bail!(
            "Notas cannot write to {}. Download the update and drag it to Applications instead.",
            bundle.parent().unwrap_or(&bundle).display()
        );
    }

    let stage_dir = std::env::temp_dir().join(format!("notas-update-{}", std::process::id()));
    std::fs::remove_dir_all(&stage_dir).ok();
    std::fs::create_dir_all(&stage_dir)?;
    let result = stage(release, &bundle, &stage_dir);
    if result.is_err() {
        std::fs::remove_dir_all(&stage_dir).ok();
    }
    result
}

fn stage(release: &Release, bundle: &Path, stage_dir: &Path) -> Result<Staged> {
    let dmg = stage_dir.join(DMG_NAME);
    run(Command::new("/usr/bin/curl")
        .args(["-fL", "--max-time", "600", "-o"])
        .arg(&dmg)
        .arg(&release.dmg_url))
    .context("download failed")?;

    let mount = stage_dir.join("mount");
    std::fs::create_dir_all(&mount)?;
    run(Command::new("/usr/bin/hdiutil")
        .args([
            "attach",
            "-nobrowse",
            "-readonly",
            "-noautoopen",
            "-mountpoint",
        ])
        .arg(&mount)
        .arg(&dmg))
    .context("could not open the downloaded disk image")?;

    let app = stage_dir.join("Notas.app");
    let copied = run(Command::new("/usr/bin/ditto")
        .arg(mount.join("Notas.app"))
        .arg(&app));
    // Always detach, even when the copy failed.
    run(Command::new("/usr/bin/hdiutil")
        .args(["detach", "-force"])
        .arg(&mount))
    .ok();
    copied.context("the disk image does not contain Notas.app")?;
    std::fs::remove_file(&dmg).ok();

    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&app))
    .context("the update's signature is not valid")?;
    run(Command::new("/usr/sbin/spctl")
        .args(["--assess", "--type", "execute"])
        .arg(&app))
    .context("macOS does not accept the update (not a notarized Developer ID build)")?;
    if let Some(current) = team_id(bundle) {
        let new = team_id(&app).unwrap_or_default();
        if new != current {
            bail!("the update is signed by a different developer ({new:?}, expected {current:?})");
        }
    }
    Ok(Staged {
        stage_dir: stage_dir.to_path_buf(),
        app,
    })
}

const SWAP_SCRIPT: &str = r#"#!/bin/sh
# args: pid new-app destination-app stage-dir
while kill -0 "$1" 2>/dev/null; do sleep 0.2; done
backup="$3.old.$$"
if mv "$3" "$backup"; then
  if ditto "$2" "$3"; then
    rm -rf "$backup"
  else
    rm -rf "$3"
    mv "$backup" "$3"
  fi
fi
open "$3"
rm -rf "$4"
"#;

/// Starts a detached helper that waits for this process to exit, swaps the
/// app and relaunches it. The caller must quit right after this returns.
pub fn install_on_exit(staged: &Staged) -> Result<()> {
    use std::os::unix::process::CommandExt as _;

    let bundle = current_bundle().context("no app bundle to replace")?;
    let script = staged.stage_dir.join("swap.sh");
    std::fs::write(&script, SWAP_SCRIPT)?;
    Command::new("/bin/sh")
        .arg(&script)
        .arg(std::process::id().to_string())
        .arg(&staged.app)
        .arg(&bundle)
        .arg(&staged.stage_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .context("could not start the installer")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("0.1.3", "0.1.2"));
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("0.1.2", "0.1.2"));
        assert!(!is_newer("0.1.1", "0.1.2"));
    }

    #[test]
    fn ignores_suffixes_and_garbage() {
        assert!(is_newer("0.2.0-beta.1", "0.1.0"));
        assert!(!is_newer("not-a-version", "0.1.0"));
        assert!(!is_newer("0.1.1", "garbage"));
    }

    #[test]
    fn parses_a_github_release() {
        let json = r#"{
            "tag_name": "v0.1.3",
            "html_url": "https://github.com/x/y/releases/tag/v0.1.3",
            "body": "  Liquid Glass.\n",
            "assets": [
                {"name": "Notas.dmg.sha256", "browser_download_url": "https://x/sha"},
                {"name": "Notas.dmg", "browser_download_url": "https://x/Notas.dmg"}
            ]
        }"#;
        let release = parse_release(json).unwrap();
        assert_eq!(release.version, "0.1.3");
        assert_eq!(release.notes, "Liquid Glass.");
        assert_eq!(release.dmg_url, "https://x/Notas.dmg");
        assert_eq!(
            release.page_url,
            "https://github.com/x/y/releases/tag/v0.1.3"
        );
    }

    #[test]
    fn rejects_a_release_without_a_dmg() {
        let json = r#"{"tag_name": "v0.1.3", "assets": []}"#;
        assert!(parse_release(json).is_err());
    }

    /// Downloads and verifies the real latest release. Needs network and takes
    /// a while: `cargo test -p notas -- --ignored stages_the_latest_release`.
    #[test]
    #[ignore]
    fn stages_the_latest_release() {
        let json = run(Command::new("/usr/bin/curl").args([
            "-fsSL",
            &format!("https://api.github.com/repos/{RELEASES_REPO}/releases/latest"),
        ]))
        .unwrap();
        let release = parse_release(&json).unwrap();
        let stage_dir = std::env::temp_dir().join("notas-update-test");
        std::fs::remove_dir_all(&stage_dir).ok();
        std::fs::create_dir_all(&stage_dir).unwrap();
        let bundle = Path::new("/Applications/Notas.app");
        let staged = stage(&release, bundle, &stage_dir).unwrap();
        assert!(staged.app.join("Contents/MacOS/notas").exists());
        std::fs::remove_dir_all(&stage_dir).ok();
    }
}
