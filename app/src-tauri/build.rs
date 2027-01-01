use std::env;
use std::path::Path;
use std::process::Command;

include!("src/statink_version.rs");
include!("src/app_version.rs");

fn main() {
    emit_versions();
    tauri_build::build()
}

/// アプリが名乗る版を `SPLABO_VERSION`、stat.ink に名乗る版を `SPLABO_STATINK_VERSION` として
/// 本体に渡す（#904・#960）。
///
/// - リリースビルド: リリース WF が Cargo.toml にタグの版（数字だけ）を書き込むので、それを使う
/// - 開発ビルド（Cargo.toml は `0.0.0-dev` のまま）: いちばん新しい `splabo-vX.Y.Z` タグの次の
///   マイナーを名乗る（`1.3.0-dev`）。タグが取れなければ Cargo.toml の版のまま
///
/// 開発ビルドはコミット ID も付けるので、HEAD やタグが動いたらこのスクリプトを走らせ直す。
/// PATH に `git` が無いときは `.git` を直接読む（#964）。
fn emit_versions() {
    let var = |name: &str| env::var(name).unwrap_or_default();
    let pre = var("CARGO_PKG_VERSION_PRE");
    let pkg = |name: &str| var(name).parse::<u64>().unwrap_or(0);
    let mut base = (
        pkg("CARGO_PKG_VERSION_MAJOR"),
        pkg("CARGO_PKG_VERSION_MINOR"),
        pkg("CARGO_PKG_VERSION_PATCH"),
    );
    let mut sha = None;
    let files = env::var("CARGO_MANIFEST_DIR").ok().and_then(|dir| GitFiles::find(Path::new(&dir)));
    if !pre.is_empty() {
        let tags = git(&["tag", "--list", "splabo-v*"]).or_else(|| files.as_ref().map(GitFiles::tag_names));
        if let Some(next) = tags.as_deref().and_then(next_dev_base) {
            base = next;
        }
        sha = git_short_sha().or_else(|| files.as_ref().and_then(GitFiles::head_short_sha));
    }
    let (major, minor, patch) = (base.0.to_string(), base.1.to_string(), base.2.to_string());
    let app_version = if pre.is_empty() {
        format!("{major}.{minor}.{patch}")
    } else {
        format!("{major}.{minor}.{patch}-{pre}")
    };
    let statink = statink_version(&major, &minor, &patch, &pre, sha.as_deref());
    println!("cargo:rustc-env=SPLABO_VERSION={app_version}");
    println!("cargo:rustc-env=SPLABO_STATINK_VERSION={statink}");
    println!("cargo:rerun-if-changed=Cargo.toml");
    if !pre.is_empty() {
        rerun_if_head_moves(files.as_ref());
    }
}

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn git_short_sha() -> Option<String> {
    git(&["rev-parse", "--short=7", "HEAD"])
}

/// HEAD・今のブランチの ref・タグ・packed-refs が変わったら走らせ直す。
/// 存在しないパスを渡すと毎回走らせ直しになるので、あるものだけ渡す。
/// `git` を呼べなければ `.git` から直接探す（#964）。
fn rerun_if_head_moves(files: Option<&GitFiles>) {
    let mut names = vec!["HEAD".to_string(), "packed-refs".to_string(), "refs/tags".to_string()];
    if let Some(head_ref) = git(&["symbolic-ref", "-q", "HEAD"]) {
        names.push(head_ref);
    }
    let mut paths: Vec<String> = names
        .iter()
        .filter_map(|p| git(&["rev-parse", "--git-path", p]))
        .filter(|path| Path::new(path).exists())
        .collect();
    if paths.is_empty() {
        if let Some(files) = files {
            paths = files.watch_paths().iter().map(|p| p.display().to_string()).collect();
        }
    }
    for path in paths {
        println!("cargo:rerun-if-changed={path}");
    }
}
