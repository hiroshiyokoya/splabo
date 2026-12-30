# splabo - Claude 作業ルール

このファイルは **splabo リポジトリの splabo 固有の運用詳細**（CI・リリースルーチン・旧コード参照・最新状況確認・依存方針・deferred）を記述する。

- **エージェント共通の運用ルール**（実装前の方針確認・PR フロー・並行作業・イシュー/トラッキング #15 更新・リポ構成・ビルドコマンド・CHANGELOG 要点・実装ハマりどころ）は **[`AGENTS.md`](./AGENTS.md) に集約**。まずそちらを読む。
- **個人全体の共通ルール**（`cd && git` 回避・ファイル操作・git 安全則など）は `~/.claude/CLAUDE.md` を参照。

> **v0.8 統合済み:** 旧 chartoon（戦績）と geartoon（ギア）は 1 バイナリ **splabo**（識別子 `com.splabo.app`・単一リポ）に統合済み。ギア機能は「ギア」タブとして取り込み済み。旧 2 識別子（`com.chartoon.app` / `com.geartoon.app`）のデータは起動時に非破壊コピーで移行される（`app/src-tauri/src/migration.rs`）。`gh -R` はすべて `hiroshiyokoya/splabo`。
>
> **スマホで見る（スマホ Web 版・v0.12.0〜）:** 同じ LAN のスマホのブラウザに、PC から画面とデータを配る。サーバーは `app/src-tauri/src/companion.rs`（静的ファイル・Cookie 認証・更新命令）、コマンドの中継は `app/src-tauri/src/web_api.rs`（許可リスト）、画面は `app/mobile.html`・`app/src/mobile/`。設計は #784。旧 Android アプリ splabo-viewer はやめた（リポはアーカイブ済み・連携コードは #830 で削除）。

---

## workspace 依存の方針

リポ構成・ビルドコマンドは [`AGENTS.md`](./AGENTS.md) を参照。依存バージョンは splabo 固有の以下に従う。

- **Rust**: `Cargo.toml` の `[workspace.dependencies]`（tauri 2.11.1 系）に寄せる。crate 側は `{ workspace = true, features = [...] }` で参照する。
- **フロント**: npm workspaces（ルート一本化 lockfile）。依存インストールはルートで `npm ci` を一度だけ。
- **UI 文言**: 新規は `app/src/i18n/locales/{ja,en}.json` のキー経由（#688）。表示言語は設定の「表示言語」。

---

## CI とリリース（単一 splabo タグ）

### CI（`.github/workflows/ci.yml`）

develop への push / PR で走る。`dorny/paths-filter` で `app/**` / `tools/**` またはルート共通ファイル（`package.json` / `package-lock.json` / `Cargo.toml` / `Cargo.lock` / `ci.yml`）に変更があれば frontend build（tsc + vite）と、Rust の `cargo clippy --all-targets -- -D warnings`（警告で落とす）・`cargo test --lib` を実行する（#536）。

### リリース

単一 splabo タグでリリースする。**develop へ直接タグを打たず、下記リリースルーチンに従う。** タグ push はユーザーが実施する。

| タグ | ワークフロー |
|------|--------------|
| `splabo-vX.Y.Z` | `.github/workflows/splabo-release.yml` |

- 旧 per-app タグ（`chartoon-v*` / `geartoon-v*`）および monorepo 化以前の `vX.Y.Z` は凍結扱い。トリガーには含めない。
- **ライセンス（#534）**: 本体は MIT、`tools/nxapi-wrapper`（nxapi の改変版を含むサイドカー）は AGPL-3.0-or-later。配布物に入る部品のライセンス一覧 `app/public/third-party-licenses.txt` は、リリース WF が各 OS のビルドの前に `tools/licenses/generate.mjs` で作り直す。リポジトリの版は手元（Windows）で作ったもので、依存を大きく変えたときは手元でも作り直す（サイドカーのビルド済み `dist/bundle.cjs` が要る）。
- **古いリリースを消してもタグは消さない**。AGPL のサイドカーの「対応するソース」を、各版のタグで入手できるようにしておくため。
- CHANGELOG は ルート `CHANGELOG.md`。

---

## リリースルーチン

リリース作業を依頼されたとき（または「リリース準備して」と言われたとき）は、以下を順番に確認・実施する。

いつ・どの単位で出すか（定期リリースと緊急リリース・マイルストーンの運用）は [`AGENTS.md`](./AGENTS.md) の「リリースの区切り方」に従う。版を Publish すると、ワークフローがマイルストーンを次の版に切り替える（#962・下の「5. リリースのあと」）。

### 1. CHANGELOG.md を更新

CHANGELOG の書き方の要点は [`AGENTS.md`](./AGENTS.md) 参照。リリース時の手順は以下。

- **先に `[Unreleased]` を整理する**（版番号に切り替える前）
  - このバージョンの開発期間内で追加→修正まで完結した記述は削除する（前バージョン利用者には見えない変更）
  - 重複や細目は要約し、利用者に見える差分だけ残す
- `[Unreleased]` セクションをバージョン番号と日付に変更する
  ```
  ## [X.Y.Z] — YYYY-MM-DD
  ```
- 新しい `[Unreleased]` セクションを先頭に追加する
- **前回タグからの差分のみを書く**（既存の出荷済みエントリには触らない）。`git log <prev-tag>..develop` で粒度を確認
- **イシュー番号・PR 番号 (`#123` 等) は書かない**

### 2. README.md を確認

- 機能説明・注意事項が最新か確認
- 大きな変更があれば更新

### 2b. リリース前スモーク（#540）

タグを打つ前に、[`docs/release-checklist.md`](./docs/release-checklist.md) を出荷バイナリ（または同等の release ビルド）で確認する。開発ビルドだけでは足りない。

### 2c. リポジトリの版は触らない（#960）

リポジトリの版（`app/src-tauri/Cargo.toml`・`app/src-tauri/tauri.conf.json`・`app/package.json`）は `0.0.0-dev` のまま固定する。リリースのたびに上げる PR は要らない。

- dev 版は、ビルド時にいちばん新しい `splabo-vX.Y.Z` タグの次のマイナーを名乗る（1.2.0 を出したら `1.3.0-dev`。緊急リリースの 1.2.1 のあとも `1.3.0-dev`）。`build.rs` がタグから決めて `SPLABO_VERSION` として渡し、画面の版表示・保存画像・stat.ink（`v1.3.0-dev+c0d78c3`・#904）・User-Agent はこれを使う
- タグを push して `git pull`（タグも取ってくる）すると、次に dev 版を作り直したときから新しい版を名乗る
- タグが取れない環境（浅い clone など）では `0.0.0-dev` のまま
- 出荷物の版は、今までどおりタグからリリース WF が書き込む

### 2d. X の告知文を書く（#961）

リリース準備 PR で、`.github/x-post.md` をその版の文面に書き換える。Publish すると、`version:` がその版と合っていれば日本語（`## ja`）と英語（`## en`）がそのまま Slack に届く。書き忘れて版が合っていなければ、CHANGELOG から日本語だけ組んだ文面になる。

- 箇条書きは利用者に見える変更から 3 つまで、短く。その回だけの一言（感想の募集など）はユーザーの希望があれば足す
- 決まった文言: 日本語は「SpLabo vX.Y.Z をリリースしました。」「更新内容」「ダウンロードはプロフィールからどうぞ。」`#スプラトゥーン3 #Splatoon3 #SpLabo`。英語は「SpLabo vX.Y.Z is out.」「What's new」「Download link in profile.」`#Splatoon3 #SpLabo`（日本語タグは落とす）
- 英語は日本語と同じ粒度で、英語の画面の言葉に合わせる（Query 名などの実装の詳細は出さない）。CHANGELOG は日本語一本のまま
- X の加重文字数 280 に収める（ASCII と改行は 1、それ以外は 2）。URL は入れない
- `node .github/scripts/x_post_file.mjs check` で確かめる。CI（`release-scripts`）でも走るので、はみ出しは準備 PR の時点で落ちる
- PR 本文に両方の文面を載せ、ユーザーが準備 PR を見る時点で確かめられるようにする

### 3. ブランチ・PR を作成してマージ

```bash
git -C D:/develop/splatoon-gear/splabo checkout -b release/vX.Y.Z
git -C D:/develop/splatoon-gear/splabo add CHANGELOG.md README.md .github/x-post.md
git -C D:/develop/splatoon-gear/splabo commit -m "chore: リリース準備 vX.Y.Z"
git -C D:/develop/splatoon-gear/splabo push origin release/vX.Y.Z
gh pr create -R hiroshiyokoya/splabo --base develop --title "chore: リリース準備 vX.Y.Z" --body "..."
```

**PR のマージはユーザーが行う。**

### 4. タグ打ち（ユーザーが実施）

リリースは単一 `splabo-vX.Y.Z` タグ（`splabo-release.yml` がトリガー）。ユーザーが develop ブランチで以下を実行：
```bash
git tag splabo-vX.Y.Z
git push origin splabo-vX.Y.Z
```

**リリース準備の PR を出したら、タグ打ちのコマンドを毎回コピペできる形で出す。** 版番号は実際の値で埋め、develop に切り替えて最新にする行から書く（リリース準備のあと、メインのフォルダは `release/vX.Y.Z` のままになっているため）。そのまま貼って実行できるように、1 つのコードブロックにまとめる。

```bash
git -C D:/develop/splatoon-gear/splabo checkout develop
git -C D:/develop/splatoon-gear/splabo pull
git -C D:/develop/splatoon-gear/splabo tag splabo-v0.12.2
git -C D:/develop/splatoon-gear/splabo push origin splabo-v0.12.2
```

ビルドが終わったら GitHub でドラフトを **Publish** する。Publish すると Slack に X 用の告知文が届く（#648）。準備 PR で `.github/x-post.md` を書いていれば、日本語と英語の 2 通（#961）。コードブロックをコピーして X に貼る（改行付き、#704）。プレリリースでは飛ばない。タグ push や CI 完了だけでは飛ばない。

### 5. リリースのあと（#962・定期リリースのみ）

Publish すると `release-milestone.yml` が、出した版 `vX.Y.Z` のマイルストーンを切り替える。手で閉じたり作ったりしない。

- 次の版 `vX.(Y+1).0` を作る（もうあれば使う）。締め日は出した版の締め日の 1 か月後、説明は「テーマ: 未定（vX.Y.Z から持ち越したものを含む）」
- 開いたまま残っているイシュー・PR を次の版へ移し、出した版のマイルストーンを閉じる
- 緊急リリース（パッチ）・プレリリースでは何もしない（そのマイルストーンが無いため）
- 結果は Actions のジョブのサマリーに出る。試すだけなら Actions から手で動かす（`dry_run` が既定で on）

手で続けること（Publish のあと、ユーザーに確かめてから）:

- 次の版のマイルストーンの説明にテーマ 1 行を書く。中身はバックログから 3〜6 件を選ぶ（AGENTS.md「リリースの区切り方」）
- トラッキング #15 に、出した版の節（リリース日）と次の版の節を足す

---

## dev 版の運用（#930）

### develop を更新したら、dev 版も最新にする

develop で dev 版（`tauri dev`）を立ち上げているときに develop を更新したら（「マージした」と言われて `git pull` したときなど）、**毎回すぐに dev 版も最新にする。言われなくてもやる。**

- 動いている dev 版（`splabo.exe`・`tauri dev`・Vite・cargo のプロセス）を止めて、起動し直す。フロントは Vite が読み直し、Rust は tauri dev が作り直すが、どこまで入ったか分かりにくいので、起動し直しにそろえる（版表示のコミット ID も新しくなる）
- `package.json` / `package-lock.json` が変わっていたら、起動し直す前に `npm ci`
- `tools/nxapi-wrapper` が変わっていたら、起動し直す前にサイドカーを作り直す（`tools/nxapi-wrapper` で `npm run build:win`）。作り直すと `tools/nxapi-remote-config.json` が上流の中身で書き換わることがある。差分が出たらコミットせず、ユーザーに伝える
- 起動し直すと、develop に入った DB の移行が実 DB で走る。develop に入ったものなのでそれでよい
- feature ブランチを試すために dev 版を切り替えているときは、develop に戻すときに最新にする

### 起動のしかた

- `app` で `npm run tauri dev`。`npm run dev:tauri` は `tauri dev` の `beforeDevCommand`（Vite だけが立つ）なので、これだけ動かしてもアプリは立ち上がらない
- Claude のシェルでは npm に PATH が通っていないことがある。そのときは PowerShell で PATH に `C:\Program Files\nodejs` と `~\.cargo\bin` を足し、`C:\Program Files\nodejs\npm.cmd --prefix D:/develop/splatoon-gear/splabo/app run tauri dev` をバックグラウンドで動かす
- 立ち上がったかは、出力の ``Running `...\target\debug\splabo.exe` `` で見る

---

## 旧 geartoon コードの参照

ギア機能は splabo に移植済み（フロント `app/src/gear/`・Rust `app/src-tauri/src/gear.rs` / `gear_crypto.rs`）。移植元の旧 geartoon 単体アプリの実装を参照したい場合は GitHub API で取得できる。

**リポジトリ:** `hiroshiyokoya/geartoon`（統合済みのアーカイブ扱い）

```bash
# ファイル一覧
gh api repos/hiroshiyokoya/geartoon/contents/<path> | python3 -c "import sys,json; [print(x['name']) for x in json.load(sys.stdin)]"
# ファイル内容
gh api repos/hiroshiyokoya/geartoon/contents/<path> --jq '.content' | base64 -d
```

---

## 最新状況確認

「最新状況を確認して」「現状どう？」など状態確認を依頼されたら、**必ず最初にローカルとリモートを同期**してから答える。stale なローカル状態で答えると古いタグ・ブランチを見落として、二度手間になる。

```bash
git fetch --all --tags --prune
git checkout develop && git pull origin develop
```

その上で: `git tag --list` / open な PR・Issue の取得 / トラッキング #15 の読み直し。

トラッキング #15 の更新手順は [`AGENTS.md`](./AGENTS.md) 参照。クローズ済みイシューは GitHub が自動的に取り消し線を引くため、トラッキング側で `[x]` を付ける必要はない。

---

## deferred（未了・将来対応）

- **完全サイドカー廃止**: nxapi サイドカー（`tools/nxapi-wrapper`）は bullet_token 生成に必要。ZNCA 3.4.0 ＋リクエスト暗号化による Rust 単独化（サイドカー完全撤廃）は別件 stretch（Phase 0b）。※置き場所のルート昇格（`app` と同階層 `tools/`）は #264 で完了済み。
