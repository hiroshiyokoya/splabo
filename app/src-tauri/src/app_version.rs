// dev 版が名乗る版を、git のタグから決める（#960）。
//
// PATH に `git` が無いときのために、`.git` を直接読む `GitFiles` もここに置く（#964）。
//
// ビルド時に版を決める `build.rs` と、`statink.rs` のテストの両方から `include!` で読み込む。
// モジュールとしては登録していない（本体のコードは `build.rs` が渡す `SPLABO_VERSION` を使う）。

/// `git tag --list` の出力から、いちばん新しい正式版のタグ（`splabo-vX.Y.Z`）の版を返す。
///
/// RC（`splabo-v1.2.0-rc.1`）や旧タグ（`chartoon-v*`・`v0.1.0`）は数えない。
fn latest_release_tag(tags: &str) -> Option<(u64, u64, u64)> {
    tags.lines()
        .filter_map(|line| {
            let mut parts = line.trim().strip_prefix("splabo-v")?.split('.');
            let major = parts.next()?.parse().ok()?;
            let minor = parts.next()?.parse().ok()?;
            let patch = parts.next()?.parse().ok()?;
            parts.next().is_none().then_some((major, minor, patch))
        })
        .max()
}

/// dev 版の版（`X.Y.Z`）。いちばん新しい正式版の次のマイナー（1.2.0 や 1.2.1 なら 1.3.0）。
///
/// 緊急リリース（パッチ）のあとも、次に出す定期リリースの版を名乗る。
fn next_dev_base(tags: &str) -> Option<(u64, u64, u64)> {
    let (major, minor, _) = latest_release_tag(tags)?;
    Some((major, minor + 1, 0))
}

/// `git` を呼べないときに `.git` を直接読む（#964）。
///
/// PATH に `git` が無いシェル（Windows の PowerShell など）からビルドしても、タグとコミット ID を取れるようにする。
/// worktree（`.git` が `gitdir: <path>` の 1 行ファイル）では、タグやブランチは `commondir` の先にある。
struct GitFiles {
    /// HEAD があるところ（worktree ならその worktree 用のディレクトリ）
    git_dir: std::path::PathBuf,
    /// refs と packed-refs があるところ（worktree でなければ `git_dir` と同じ）
    common_dir: std::path::PathBuf,
}

impl GitFiles {
    /// `start` から上へ辿って `.git` を探す。
    fn find(start: &std::path::Path) -> Option<GitFiles> {
        let mut dir = Some(start);
        while let Some(d) = dir {
            let dot_git = d.join(".git");
            let git_dir = if dot_git.is_dir() {
                Some(dot_git)
            } else if dot_git.is_file() {
                let text = std::fs::read_to_string(&dot_git).ok()?;
                let path = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim().to_string();
                Some(d.join(path))
            } else {
                None
            };
            if let Some(git_dir) = git_dir {
                let common_dir = match std::fs::read_to_string(git_dir.join("commondir")) {
                    Ok(text) => git_dir.join(text.trim()),
                    Err(_) => git_dir.clone(),
                };
                return Some(GitFiles { git_dir, common_dir });
            }
            dir = d.parent();
        }
        None
    }

    /// `packed-refs` の `<sha> <ref>` の行。コメント（`#`）と注釈タグの中身（`^`）は飛ばす。
    fn packed_refs(&self) -> Vec<(String, String)> {
        let text = std::fs::read_to_string(self.common_dir.join("packed-refs")).unwrap_or_default();
        text.lines()
            .filter(|l| !l.starts_with('#') && !l.starts_with('^'))
            .filter_map(|l| {
                let (sha, name) = l.trim().split_once(' ')?;
                Some((sha.to_string(), name.trim().to_string()))
            })
            .collect()
    }

    /// タグの名前を 1 行に 1 つ（`git tag --list` と同じ形）。
    fn tag_names(&self) -> String {
        let mut names: Vec<String> = self
            .packed_refs()
            .into_iter()
            .filter_map(|(_, name)| name.strip_prefix("refs/tags/").map(str::to_string))
            .collect();
        if let Ok(entries) = std::fs::read_dir(self.common_dir.join("refs/tags")) {
            names.extend(entries.flatten().filter_map(|e| e.file_name().into_string().ok()));
        }
        names.join("\n")
    }

    /// HEAD のブランチの ref（`refs/heads/develop`）。detached HEAD なら `None`。
    fn head_ref(&self) -> Option<String> {
        let head = std::fs::read_to_string(self.git_dir.join("HEAD")).ok()?;
        Some(head.trim().strip_prefix("ref:")?.trim().to_string())
    }

    /// HEAD のコミットの短縮 ID（7 桁）。
    fn head_short_sha(&self) -> Option<String> {
        let head = std::fs::read_to_string(self.git_dir.join("HEAD")).ok()?;
        let sha = match self.head_ref() {
            None => head.trim().to_string(),
            Some(name) => [&self.git_dir, &self.common_dir]
                .iter()
                .find_map(|dir| std::fs::read_to_string(dir.join(&name)).ok())
                .map(|s| s.trim().to_string())
                .or_else(|| self.packed_refs().into_iter().find(|(_, n)| *n == name).map(|(s, _)| s))?,
        };
        (sha.len() >= 7 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then(|| sha[..7].to_string())
    }

    /// HEAD・今のブランチの ref・タグ・packed-refs のうち、あるもの（動いたらビルドスクリプトを走らせ直す）。
    fn watch_paths(&self) -> Vec<std::path::PathBuf> {
        let mut paths = vec![
            self.git_dir.join("HEAD"),
            self.common_dir.join("packed-refs"),
            self.common_dir.join("refs/tags"),
        ];
        if let Some(name) = self.head_ref() {
            paths.push(self.common_dir.join(name));
        }
        paths.retain(|p| p.exists());
        paths
    }
}
