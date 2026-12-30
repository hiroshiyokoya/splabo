// dev 版が名乗る版を、git のタグから決める（#960）。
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
