//! stat.ink API v3 へのバトルデータアップロード。
//!
//! s3s (https://github.com/frozenpandaman/s3s) の prepare_battle_result / set_scoreboard を参考に、
//! vsHistoryDetail の raw_json から直接ペイロードを構築する。
//! ブキ・ステージは stat.ink API への逆引きを行わず、Nintendo の base64 ID を
//! デコードした数値 ID（stat.ink のエイリアスとして受理される）をそのまま送る。

use reqwest::Client;
use tauri::{AppHandle, Emitter};

/// stat.ink の `agent_version`（`v1.0.0`）。build.rs が `src/statink_version.rs` で組み立てる。
///
/// 開発ビルド（版が `1.3.0-dev`・#960）は `v1.3.0-dev+c0d78c3` のようにコミット ID まで付け、
/// 正式版から送ったバトルと見分けられるようにする（#904）。
const AGENT_VERSION: &str = env!("SPLABO_STATINK_VERSION");

/// stat.ink への HTTP リクエストに付与する User-Agent。
/// 他クライアント（s3s 等）の表示形式に揃えてバージョン部分を `v` 始まりにする。
const USER_AGENT: &str = concat!("splabo/chartoon/", env!("SPLABO_STATINK_VERSION"));

/// stat.ink への通信・HTTP 失敗を、#399 の `FailureKind` で分類したうえで
/// 機械可読プリフィクス付きのエラー文字列にする（#402）。
///
/// これにより、握りつぶさず返した失敗をフロントの `parseFetchError` が
/// `UPSTREAM_UNAVAILABLE` / `AUTH_EXPIRED` / `NETWORK` として扱える。
/// `Unknown` はプリフィクスを付けない（既存の流儀に合わせる）。
fn classified_upload_error(status: Option<u16>, detail: impl std::fmt::Display) -> String {
    let detail = detail.to_string();
    let kind = crate::nxapi::classify_failure(status, None, &detail);
    match kind.code() {
        Some(code) => format!("{code}: {detail}"),
        None => detail,
    }
}

// s3s と同じ UUID5 名前空間。同一バトルで s3s と UUID が一致するため stat.ink 側で重複排除される。
const S3S_NAMESPACE_BYTES: [u8; 16] = [
    0xb3, 0xa2, 0xdb, 0xf5,
    0x2c, 0x09,
    0x47, 0x92,
    0xb7, 0x8c,
    0x00, 0xb5, 0x48, 0xb7, 0x0a, 0xeb,
];

// ---------------------------------------------------------------------------
// base64 ID デコード
// ---------------------------------------------------------------------------

/// Nintendo の base64 エンコード ID をデコードしてプレフィックスを除去する。
/// `VsStage-10` → `10`（数値）、`VsHistoryDetail-u-...` → そのまま文字列。
fn b64d(b64str: &str) -> String {
    use base64::Engine;
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64str) else {
        return b64str.to_string();
    };
    let Ok(s) = String::from_utf8(bytes) else {
        return b64str.to_string();
    };
    s
}

/// base64 ID をデコードして stat.ink に渡す値（数値 or 文字列）を返す。
fn decode_id(b64str: &str) -> serde_json::Value {
    let s = b64d(b64str);
    // 既知プレフィックスを除去
    for prefix in &["Weapon-", "VsStage-", "VsMode-", "VsRule-"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            if let Ok(n) = rest.parse::<i64>() {
                return serde_json::json!(n);
            }
        }
    }
    // VsHistoryDetail など文字列のまま返すもの
    serde_json::json!(s)
}

// ---------------------------------------------------------------------------
// UUID 生成（s3s と同一ロジック）
// ---------------------------------------------------------------------------

/// バトル ID の base64 から UUID v5 を生成する（s3s と同一）。
pub fn battle_uuid(battle_id_b64: &str) -> String {
    let full_id = b64d(battle_id_b64);
    // 末尾 52 文字: "YYYYMMDDTHHMMSS_xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
    let suffix = if full_id.len() >= 52 {
        &full_id[full_id.len() - 52..]
    } else {
        &full_id
    };
    let namespace = uuid::Uuid::from_bytes(S3S_NAMESPACE_BYTES);
    uuid::Uuid::new_v5(&namespace, suffix.as_bytes()).to_string()
}

// ---------------------------------------------------------------------------
// RGBA → hex
// ---------------------------------------------------------------------------

fn rgba_to_hex(color: &serde_json::Value) -> Option<String> {
    let r = (color.get("r")?.as_f64()? * 255.0) as u8;
    let g = (color.get("g")?.as_f64()? * 255.0) as u8;
    let b = (color.get("b")?.as_f64()? * 255.0) as u8;
    let a = (color.get("a")?.as_f64()? * 255.0) as u8;
    Some(format!("{r:02x}{g:02x}{b:02x}{a:02x}"))
}

// ---------------------------------------------------------------------------
// ギアパワー（アビリティ）
// ---------------------------------------------------------------------------

/// 画像 URL を stat.ink ペイロード用 JSON 値（文字列 or null）に変換する。
/// 未知ハッシュも null として扱う（API 互換を優先）。
fn ability_value(url: &str) -> serde_json::Value {
    match crate::abilities::ability_key_from_url(url).flatten() {
        Some(key) => serde_json::json!(key),
        None      => serde_json::Value::Null,
    }
}

/// 単一ギア（headGear / clothingGear / shoesGear）を stat.ink 形式に変換する。
fn build_gear(gear: &serde_json::Value) -> serde_json::Value {
    let primary_url = gear
        .pointer("/primaryGearPower/image/url")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let secondary: Vec<serde_json::Value> = gear
        .get("additionalGearPowers")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|g| {
                    let url = g.pointer("/image/url").and_then(|v| v.as_str()).unwrap_or("");
                    ability_value(url)
                })
                .collect()
        })
        .unwrap_or_default();

    serde_json::json!({
        "primary_ability":     ability_value(primary_url),
        "secondary_abilities": secondary,
    })
}

// ---------------------------------------------------------------------------
// プレイヤー構造体の構築（s3s の set_scoreboard に相当）
// ---------------------------------------------------------------------------

fn build_player(player: &serde_json::Value, rank_in_team: usize) -> serde_json::Value {
    let is_myself = player.get("isMyself").and_then(|v| v.as_bool()).unwrap_or(false);
    let weapon_b64 = player.pointer("/weapon/id").and_then(|v| v.as_str()).unwrap_or("");
    let inked = player.get("paint").and_then(|v| v.as_i64()).unwrap_or(0);

    let mut p = serde_json::json!({
        "me":           if is_myself { "yes" } else { "no" },
        "weapon":       decode_id(weapon_b64),
        "inked":        if inked > 0 { serde_json::json!(inked) } else { serde_json::Value::Null },
        "rank_in_team": rank_in_team,
    });

    if let Some(name) = player.get("name").and_then(|v| v.as_str()) {
        p["name"] = serde_json::json!(name);
    }
    if let Some(byname) = player.get("byname").and_then(|v| v.as_str()) {
        p["splashtag_title"] = serde_json::json!(byname);
    }
    if let Some(name_id) = player.get("nameId").and_then(|v| v.as_str()) {
        p["number"] = serde_json::json!(name_id);
    }
    if let Some(species) = player.get("species").and_then(|v| v.as_str()) {
        p["species"] = serde_json::json!(species.to_lowercase());
    }

    match player.get("result") {
        Some(result) if !result.is_null() => {
            // Nintendo の result["kill"] は kill+assist（kill_or_assist）
            let kill_or_assist = result.get("kill").and_then(|v| v.as_i64()).unwrap_or(0);
            let assist         = result.get("assist").and_then(|v| v.as_i64()).unwrap_or(0);
            p["kill_or_assist"] = serde_json::json!(kill_or_assist);
            p["assist"]         = serde_json::json!(assist);
            p["kill"]           = serde_json::json!(kill_or_assist - assist);
            p["death"]          = serde_json::json!(result.get("death").and_then(|v| v.as_i64()).unwrap_or(0));
            p["special"]        = serde_json::json!(result.get("special").and_then(|v| v.as_i64()).unwrap_or(0));
            // トリカラーバトルのウルトラ信号試行数。それ以外のモードでは null
            if let Some(noroshi) = result.get("noroshiTry").and_then(|v| v.as_i64()) {
                p["signal"] = serde_json::json!(noroshi);
            }
            p["disconnected"]   = serde_json::json!("no");

            // ギアパワー（接続継続プレイヤーのみ）
            let mut gears = serde_json::json!({});
            if let Some(g) = player.get("headGear")     { gears["headgear"] = build_gear(g); }
            if let Some(g) = player.get("clothingGear") { gears["clothing"] = build_gear(g); }
            if let Some(g) = player.get("shoesGear")    { gears["shoes"]    = build_gear(g); }
            if !gears.as_object().map(|o| o.is_empty()).unwrap_or(true) {
                p["gears"] = gears;
            }
        }
        _ => {
            p["disconnected"] = serde_json::json!("yes");
        }
    }

    p
}

fn build_team_players(players_val: Option<&serde_json::Value>) -> Vec<serde_json::Value> {
    players_val
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .enumerate()
                .map(|(i, p)| build_player(p, i + 1))
                .collect()
        })
        .unwrap_or_default()
}

/// ウデマエ文字列を stat.ink の (rank, s_plus) 形式に分解する。
/// 例:
///   "S+0"  → ("s+", Some(0))
///   "S+12" → ("s+", Some(12))
///   "S"    → ("s",  None)
///   "A+"   → ("a+", None)
/// s3s の `re.split('([0-9]+)', child["udemae"].lower())` と同等。
/// DB の `rank_before` / `rank_before_s_plus` もこの形で持つ（#912・stat.ink から取り込んだ行と揃える）。
pub(crate) fn parse_udemae(s: &str) -> (String, Option<i64>) {
    let lower = s.to_lowercase();
    match lower.find(|c: char| c.is_ascii_digit()) {
        Some(pos) => {
            let rank = lower[..pos].to_string();
            let num: Option<i64> = lower[pos..].parse().ok();
            (rank, num)
        }
        None => (lower, None),
    }
}

/// 詳細の JSON に `udemae` が無ければ、DB の列から作ったウデマエ（"S+15" など）を入れる（#912）。
/// 詳細に値があるときはそちらを優先して触らない。
fn fill_udemae_from_column(detail: &mut serde_json::Value, udemae: Option<&str>) {
    let Some(udemae) = udemae.filter(|s| !s.is_empty()) else { return };
    if detail.pointer("/udemae").and_then(|v| v.as_str()).is_some() {
        return;
    }
    if let Some(obj) = detail.as_object_mut() {
        obj.insert("udemae".to_string(), serde_json::json!(udemae));
    }
}

// ---------------------------------------------------------------------------
// メインのペイロード構築（s3s の prepare_battle_result に相当）
// ---------------------------------------------------------------------------

/// vsHistoryDetail JSON から stat.ink POST ペイロードを構築する。
/// stat.ink 用ペイロードを構築する。
/// - `detail`: vsHistoryDetail（バトル単体の詳細）
/// - `parent`: 該当バトルが所属する historyGroup の親オブジェクト
///   （`bankaraMatchChallenge` または `xMatchMeasurement`）。
///   各 historyGroup の最新バトルのみ非 None。それ以外は None。
fn build_payload(detail: &serde_json::Value, parent: Option<&serde_json::Value>) -> serde_json::Value {
    let mut payload = serde_json::json!({});

    // --- UUID ---
    if let Some(id_b64) = detail.get("id").and_then(|v| v.as_str()) {
        payload["uuid"] = serde_json::json!(battle_uuid(id_b64));
    }

    // --- Lobby ---
    let mode = detail.pointer("/vsMode/mode").and_then(|v| v.as_str()).unwrap_or("");
    payload["lobby"] = serde_json::json!(match mode {
        "REGULAR" => "regular",
        "BANKARA" => {
            let bm = detail.pointer("/bankaraMatch/mode").and_then(|v| v.as_str()).unwrap_or("");
            if bm == "CHALLENGE" { "bankara_challenge" } else { "bankara_open" }
        }
        "X_MATCH" => "xmatch",
        "PRIVATE" => "private",
        "FEST" => {
            // オープン/チャレンジの判定は splatnet3.rs の FEST 分岐と揃える（#306）。
            // フェスパワー（myFestPower）はチャレンジにしか付かないため主たる根拠にし、
            // 従来の VsMode-7 判定も OR で併用する（オープンはどちらも満たさない）。
            let mode_id_b64 = detail.pointer("/vsMode/id").and_then(|v| v.as_str()).unwrap_or("");
            let mode_id = b64d(mode_id_b64).replace("VsMode-", "").parse::<i64>().unwrap_or(0);
            let has_fest_power = detail
                .pointer("/festMatch/myFestPower")
                .map(|v| !v.is_null())
                .unwrap_or(false);
            if mode_id == 7 || has_fest_power { "splatfest_challenge" } else { "splatfest_open" }
        }
        "LEAGUE" => "event",
        other => other,
    });

    // --- Rule ---
    let rule_raw = detail.pointer("/vsRule/rule").and_then(|v| v.as_str()).unwrap_or("");
    let rule_slug = match rule_raw {
        "TURF_WAR"  => "nawabari",
        "AREA"      => "area",
        "LOFT"      => "yagura",
        "GOAL"      => "hoko",
        "CLAM"      => "asari",
        "TRI_COLOR" => "tricolor",
        other       => other,
    };
    payload["rule"] = serde_json::json!(rule_slug);

    // --- Stage ---
    let stage_b64 = detail.pointer("/vsStage/id").and_then(|v| v.as_str()).unwrap_or("");
    payload["stage"] = decode_id(stage_b64);

    // --- 自分のスタッツ ---
    if let Some(players) = detail.pointer("/myTeam/players").and_then(|v| v.as_array()) {
        for (i, player) in players.iter().enumerate() {
            if player.get("isMyself").and_then(|v| v.as_bool()).unwrap_or(false) {
                let weapon_b64 = player.pointer("/weapon/id").and_then(|v| v.as_str()).unwrap_or("");
                payload["weapon"]       = decode_id(weapon_b64);
                payload["inked"]        = serde_json::json!(player.get("paint").and_then(|v| v.as_i64()).unwrap_or(0));
                payload["rank_in_team"] = serde_json::json!(i + 1);
                if let Some(species) = player.get("species").and_then(|v| v.as_str()) {
                    payload["species"] = serde_json::json!(species.to_lowercase());
                }
                if let Some(result) = player.get("result") {
                    if !result.is_null() {
                        let koa    = result.get("kill")   .and_then(|v| v.as_i64()).unwrap_or(0);
                        let assist = result.get("assist") .and_then(|v| v.as_i64()).unwrap_or(0);
                        payload["kill_or_assist"] = serde_json::json!(koa);
                        payload["assist"]         = serde_json::json!(assist);
                        payload["kill"]           = serde_json::json!(koa - assist);
                        payload["death"]          = serde_json::json!(result.get("death")  .and_then(|v| v.as_i64()).unwrap_or(0));
                        payload["special"]        = serde_json::json!(result.get("special").and_then(|v| v.as_i64()).unwrap_or(0));
                    }
                }
                break;
            }
        }
    }

    // --- チーム合計塗りポイント ---
    let sum_paint = |path: &str| -> i64 {
        detail.pointer(path)
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().map(|p| p.get("paint").and_then(|v| v.as_i64()).unwrap_or(0)).sum())
            .unwrap_or(0)
    };
    let our_inked   = sum_paint("/myTeam/players");
    let their_inked = sum_paint("/otherTeams/0/players");
    if our_inked   > 0 { payload["our_team_inked"]   = serde_json::json!(our_inked); }
    if their_inked > 0 { payload["their_team_inked"] = serde_json::json!(their_inked); }

    // --- 勝敗 ---
    payload["result"] = serde_json::json!(match detail.get("judgement").and_then(|v| v.as_str()).unwrap_or("") {
        "WIN"                    => "win",
        "LOSE" | "DEEMED_LOSE"   => "lose",
        "EXEMPTED_LOSE"          => "exempted_lose",
        "DRAW"                   => "draw",
        _                        => "lose",
    });

    // --- ルール別スコア ---
    if rule_slug == "nawabari" || rule_slug == "tricolor" {
        // ナワバリ: 塗り占有率
        if let Some(r) = detail.pointer("/myTeam/result/paintRatio").and_then(|v| v.as_f64()) {
            payload["our_team_percent"] = serde_json::json!((r * 1000.0).round() / 10.0);
        }
        if let Some(r) = detail.pointer("/otherTeams/0/result/paintRatio").and_then(|v| v.as_f64()) {
            payload["their_team_percent"] = serde_json::json!((r * 1000.0).round() / 10.0);
        }
    } else {
        // ガチマ: KO有無・カウント
        let knockout_raw = detail.get("knockout").and_then(|v| v.as_str()).unwrap_or("NEITHER");
        payload["knockout"] = serde_json::json!(
            if knockout_raw != "NEITHER" && !knockout_raw.is_empty() { "yes" } else { "no" }
        );
        if let Some(s) = detail.pointer("/myTeam/result/score").and_then(|v| v.as_i64()) {
            payload["our_team_count"] = serde_json::json!(s);
        }
        if let Some(s) = detail.pointer("/otherTeams/0/result/score").and_then(|v| v.as_i64()) {
            payload["their_team_count"] = serde_json::json!(s);
        }
    }

    // --- 時刻 ---
    if let Some(played_time) = detail.get("playedTime").and_then(|v| v.as_str()) {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(played_time) {
            let start_ts = dt.timestamp();
            payload["start_at"] = serde_json::json!(start_ts);
            let duration = detail.get("duration").and_then(|v| v.as_i64()).unwrap_or(0);
            if duration > 0 {
                payload["end_at"] = serde_json::json!(start_ts + duration);
            }
        }
    }

    // --- チームカラー ---
    if let Some(color) = detail.pointer("/myTeam/color") {
        if let Some(hex) = rgba_to_hex(color) {
            payload["our_team_color"] = serde_json::json!(hex);
        }
    }
    if let Some(color) = detail.pointer("/otherTeams/0/color") {
        if let Some(hex) = rgba_to_hex(color) {
            payload["their_team_color"] = serde_json::json!(hex);
        }
    }

    // --- スコアボード ---
    let our_players   = build_team_players(detail.pointer("/myTeam/players"));
    let their_players = build_team_players(detail.pointer("/otherTeams/0/players"));
    if !our_players.is_empty()   { payload["our_team_players"]   = serde_json::json!(our_players); }
    if !their_players.is_empty() { payload["their_team_players"] = serde_json::json!(their_players); }

    // トリカラー
    if rule_slug == "tricolor" {
        if let Some(color) = detail.pointer("/otherTeams/1/color") {
            if let Some(hex) = rgba_to_hex(color) {
                payload["third_team_color"] = serde_json::json!(hex);
            }
        }
        let third_players = build_team_players(detail.pointer("/otherTeams/1/players"));
        if !third_players.is_empty() { payload["third_team_players"] = serde_json::json!(third_players); }

        if let Some(r) = detail.pointer("/otherTeams/1/result/paintRatio").and_then(|v| v.as_f64()) {
            payload["third_team_percent"] = serde_json::json!((r * 1000.0).round() / 10.0);
        }
        let third_inked: i64 = detail.pointer("/otherTeams/1/players")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().map(|p| p.get("paint").and_then(|v| v.as_i64()).unwrap_or(0)).sum())
            .unwrap_or(0);
        if third_inked > 0 { payload["third_team_inked"] = serde_json::json!(third_inked); }
    }

    // --- バンカラ追加情報 ---
    // s3s と同じ排他ロジック：bankaraPower が取れたらそちら、無ければ weaponPower。
    // GraphQL レスポンス上、両方が同時に入ることは観測されていない。
    if mode == "BANKARA" {
        if let Some(exp) = detail.pointer("/bankaraMatch/earnedUdemaePoint").and_then(|v| v.as_i64()) {
            payload["rank_exp_change"] = serde_json::json!(exp);
        }
        if let Some(power) = detail.pointer("/bankaraMatch/bankaraPower/power").and_then(|v| v.as_f64()) {
            payload["bankara_power_after"] = serde_json::json!(power);
        } else if let Some(power) = detail.pointer("/bankaraMatch/weaponPower").and_then(|v| v.as_f64()) {
            payload["series_weapon_power_after"] = serde_json::json!(power);
        }
    }

    // --- X マッチ ---
    // lastXPower はバトル直前の値なので `x_power_before` で送る（s3s 準拠）。
    if mode == "X_MATCH" {
        if let Some(power) = detail.pointer("/xMatch/lastXPower").and_then(|v| v.as_f64()) {
            payload["x_power_before"] = serde_json::json!(power);
        }
    }

    // --- 履歴クエリの親ノード由来の情報 ---
    // parent は各 historyGroup の最新バトルにだけ紐付いている（s3s 準拠）。
    // - バンカラチャレンジ: bankaraMatchChallenge.winCount / loseCount / udemaeAfter / isPromo
    // - X マッチ評価戦:    xMatchMeasurement.winCount / loseCount / xPowerAfter
    if let Some(p) = parent {
        // セット累計勝敗（バンカラチャレンジ・X マッチ評価戦の両方）
        if let Some(w) = p.pointer("/winCount").and_then(|v| v.as_i64()) {
            if let Some(l) = p.pointer("/loseCount").and_then(|v| v.as_i64()) {
                payload["challenge_win"]  = serde_json::json!(w);
                payload["challenge_lose"] = serde_json::json!(l);
            }
        }
        // X マッチ評価戦のセット確定後パワー
        if mode == "X_MATCH" {
            if let Some(after) = p.pointer("/xPowerAfter").and_then(|v| v.as_f64()) {
                payload["x_power_after"] = serde_json::json!(after);
            }
        }
        // バンカラチャレンジのランク変動と昇格戦判定
        if mode == "BANKARA" {
            // 昇格戦か
            if let Some(is_promo) = p.pointer("/isPromo").and_then(|v| v.as_bool()) {
                payload["rank_up_battle"] = serde_json::json!(if is_promo { "yes" } else { "no" });
            }
            // バトル直前のウデマエ（vsHistoryDetail に udemae フィールドがあれば）
            let before_str = detail.pointer("/udemae")
                .or_else(|| detail.pointer("/bankaraMatch/udemae"))
                .and_then(|v| v.as_str());
            if let Some(s) = before_str {
                let (rank, sp) = parse_udemae(s);
                payload["rank_before"] = serde_json::json!(rank);
                if let Some(sp) = sp {
                    payload["rank_before_s_plus"] = serde_json::json!(sp);
                }
            }
            // 確定後ウデマエ（最新バトルなので udemaeAfter は最終値）
            // s3s 流：udemaeAfter があれば rank_after に、無ければ rank_before と同じにする
            let after_str = p.pointer("/udemaeAfter").and_then(|v| v.as_str()).or(before_str);
            if let Some(s) = after_str {
                let (rank, sp) = parse_udemae(s);
                payload["rank_after"] = serde_json::json!(rank);
                if let Some(sp) = sp {
                    payload["rank_after_s_plus"] = serde_json::json!(sp);
                }
            }
        }
    }

    // --- フェスマッチ ---
    if mode == "FEST" {
        // ドラゴンマッチ / カイマス（CONCH_SHELL_SCRAMBLE）の倍率
        if let Some(t) = detail.pointer("/festMatch/dragonMatchType").and_then(|v| v.as_str()) {
            match t {
                "DECUPLE"                 => payload["fest_dragon"] = serde_json::json!("10x"),
                "DRAGON"                  => payload["fest_dragon"] = serde_json::json!("100x"),
                "DOUBLE_DRAGON"           => payload["fest_dragon"] = serde_json::json!("333x"),
                "CONCH_SHELL_SCRAMBLE"    => payload["conch_clash"] = serde_json::json!("1x"),
                "CONCH_SHELL_SCRAMBLE_10" => payload["conch_clash"] = serde_json::json!("10x"),
                "CONCH_SHELL_SCRAMBLE_33" => payload["conch_clash"] = serde_json::json!("33x"),
                _ => {} // NORMAL は送らない
            }
        }
        // フェス貢献度
        if let Some(c) = detail.pointer("/festMatch/contribution").and_then(|v| v.as_i64()) {
            payload["clout_change"] = serde_json::json!(c);
        }
        // フェスパワー（PRO のみ。それ以外は null）
        if let Some(power) = detail.pointer("/festMatch/myFestPower").and_then(|v| v.as_f64()) {
            payload["fest_power"] = serde_json::json!(power);
        }
        // フェスマッチのチームテーマ名（フェス陣営名）
        if let Some(t) = detail.pointer("/myTeam/festTeamName").and_then(|v| v.as_str()) {
            payload["our_team_theme"] = serde_json::json!(t);
        }
        if let Some(t) = detail.pointer("/otherTeams/0/festTeamName").and_then(|v| v.as_str()) {
            payload["their_team_theme"] = serde_json::json!(t);
        }
        if let Some(t) = detail.pointer("/otherTeams/1/festTeamName").and_then(|v| v.as_str()) {
            payload["third_team_theme"] = serde_json::json!(t);
        }
    }

    // --- トリカラー（攻守の役割）---
    // myTeam / otherTeams[i].tricolorRole: "ATTACK1" / "ATTACK2" / "DEFENSE"
    // stat.ink キー: "attacker" / "defender"
    let to_role = |s: &str| match s {
        "DEFENSE" => Some("defender"),
        "ATTACK1" | "ATTACK2" => Some("attacker"),
        _ => None,
    };
    if let Some(r) = detail.pointer("/myTeam/tricolorRole").and_then(|v| v.as_str()).and_then(to_role) {
        payload["our_team_role"] = serde_json::json!(r);
    }
    if let Some(r) = detail.pointer("/otherTeams/0/tricolorRole").and_then(|v| v.as_str()).and_then(to_role) {
        payload["their_team_role"] = serde_json::json!(r);
    }
    if let Some(r) = detail.pointer("/otherTeams/1/tricolorRole").and_then(|v| v.as_str()).and_then(to_role) {
        payload["third_team_role"] = serde_json::json!(r);
    }

    // --- イベントマッチ ---
    if mode == "LEAGUE" {
        // leagueMatchEvent.id は base64 のまま stat.ink に渡す（s3s 準拠）。
        // decode して "LeagueMatchEvent-<hash>" にすると stat.ink は "Event is invalid." で 400 を返す。
        if let Some(id_b64) = detail.pointer("/leagueMatch/leagueMatchEvent/id").and_then(|v| v.as_str()) {
            payload["event"] = serde_json::json!(id_b64);
        }
        if let Some(power) = detail.pointer("/leagueMatch/myLeaguePower").and_then(|v| v.as_f64()) {
            payload["event_power"] = serde_json::json!(power);
        }
    }

    // --- 自動取得フラグ ---
    // splabo が自動アップロードした事を明示（s3s 準拠）
    payload["automated"] = serde_json::json!("yes");

    // --- メダル ---
    if let Some(awards) = detail.get("awards").and_then(|v| v.as_array()) {
        let medals: Vec<serde_json::Value> = awards.iter()
            .filter_map(|a| a.get("name").and_then(|v| v.as_str()).map(|s| serde_json::json!(s)))
            .collect();
        if !medals.is_empty() {
            payload["medals"] = serde_json::json!(medals);
        }
    }

    // --- エージェント情報 ---
    payload["agent"]         = serde_json::json!("splabo/chartoon");
    payload["agent_version"] = serde_json::json!(AGENT_VERSION);
    // automated は既に上で "yes" を入れている（s3s 準拠の文字列値）

    // --- 生 JSON（s3s 準拠の保険データ）---
    // 将来 stat.ink 側でフィールド追加された時に過去データから再パースできるよう、
    // vsHistoryDetail のレスポンス全体を JSON 文字列で添付する。
    payload["splatnet_json"] = serde_json::json!(detail.to_string());

    payload
}

// ---------------------------------------------------------------------------
// ヘルパー
// ---------------------------------------------------------------------------

/// POST レスポンスから stat.ink 内部 UUID を取得する。
/// X-Battle-ID ヘッダーが最優先。なければ fallback（client_uuid）を返す。
fn extract_internal_uuid(resp: &reqwest::Response, fallback: &str) -> String {
    resp.headers()
        .get("x-battle-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| fallback.to_string())
}

/// POST レスポンスの Location ヘッダから screen_name を抽出する。
/// `https://stat.ink/@<screen_name>/spl3/<uuid>` 形式を想定。
fn extract_screen_name(resp: &reqwest::Response) -> Option<String> {
    let location = resp.headers().get("location")?.to_str().ok()?;
    // `@` 以降 `/` までを screen_name とする
    let start = location.find("/@")? + 2;
    let rest  = &location[start..];
    let end   = rest.find('/')?;
    Some(rest[..end].to_string())
}

// ---------------------------------------------------------------------------
// アップロード
// ---------------------------------------------------------------------------

/// statink_uuid が未設定のバトル（detail_fetched=1 のみ）を stat.ink へアップロードする。
/// `limit`: Some(n) のとき最大 n 件だけ処理する（テスト用）。
/// 返り値: アップロード成功件数。
pub async fn upload_pending_battles(
    pool: &crate::db::DbPool,
    client: &Client,
    api_key: &str,
    limit: Option<usize>,
    app: Option<&AppHandle>,
) -> Result<usize, String> {
    if api_key.is_empty() {
        return Ok(0);
    }

    let mut battles = crate::db::get_battles_not_uploaded(pool).await?;
    if let Some(n) = limit {
        battles.truncate(n);
    }
    if battles.is_empty() {
        return Ok(0);
    }

    let mut uploaded = 0usize;
    let mut screen_name_emitted = false;

    for battle in &battles {
        // raw_json は detail_fetched 後は vsHistoryDetail の内容
        let mut detail: serde_json::Value = match serde_json::from_str(&battle.raw_json) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("[stat.ink] raw_json パース失敗 id={}: {e}", &battle.id[..battle.id.len().min(20)]);
                continue;
            }
        };
        // バトル前のウデマエは一覧クエリにしか無く、詳細の raw_json には入らない（#912）。
        // 一覧から保存した列の値を補って、s3s と同じく rank_before を送る。
        fill_udemae_from_column(&mut detail, battle.udemae_before.as_deref());

        // parent_json は履歴クエリの親ノード（最新バトルのみ非 NULL）
        let parent: Option<serde_json::Value> = battle.parent_json.as_deref()
            .and_then(|s| serde_json::from_str(s).ok());

        let payload = build_payload(&detail, parent.as_ref());

        let uuid = payload["uuid"].as_str().unwrap_or("").to_string();
        if uuid.is_empty() {
            log::warn!("[stat.ink] UUID 生成失敗、スキップ: id={}", &battle.id[..battle.id.len().min(20)]);
            continue;
        }

        let resp = client
            .post("https://stat.ink/api/v3/battle")
            .header("Authorization", format!("Bearer {api_key}"))
            .header("Content-Type", "application/json")
            .header("User-Agent", USER_AGENT)
            .json(&payload)
            .send()
            .await;

        match resp {
            Ok(r) if r.status().as_u16() == 201 => {
                // 新規・重複どちらも 201。X-Battle-ID ヘッダーに内部 UUID が入っている。
                let internal_uuid = extract_internal_uuid(&r, &uuid);
                let found = r.headers().get("x-found")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s == "?1")  // ?1 = already existed
                    .unwrap_or(false);
                if found {
                    log::info!(
                        "[stat.ink] スキップ (重複) id={}…",
                        &battle.id[..battle.id.len().min(20)]
                    );
                }

                // Location ヘッダから screen_name を抽出し、本セッション中で 1 度だけ通知する。
                if !screen_name_emitted {
                    if let (Some(app), Some(name)) = (app, extract_screen_name(&r)) {
                        let _ = app.emit("statink_screen_name_detected", &name);
                        log::info!("[stat.ink] screen_name 取得: {name}");
                        screen_name_emitted = true;
                    }
                }

                crate::db::mark_statink_uploaded(pool, &battle.id, &internal_uuid).await?;
                uploaded += 1;
            }
            Ok(r) => {
                let status = r.status();
                let body = r.text().await.unwrap_or_default();
                let snippet = &body[..body.len().min(500)];
                log::warn!("[stat.ink] アップロード失敗: status={status} body={snippet}");
                // 5xx（stat.ink 側の不調）・401/403（API キー無効）は**全件に波及する**ので、
                // これ以上ループを回さず失敗として返す（#402）。握りつぶさずフロントへ伝える。
                // 422 等の個別バトル起因の拒否はこの限りではなく、次のバトルへ進む。
                let kind = crate::nxapi::classify_failure(Some(status.as_u16()), None, snippet);
                use crate::nxapi::FailureKind;
                if matches!(kind, FailureKind::UpstreamUnavailable | FailureKind::AuthExpired) {
                    return Err(classified_upload_error(
                        Some(status.as_u16()),
                        format!("stat.ink アップロード失敗 (status={status})"),
                    ));
                }
            }
            Err(e) => {
                // タイムアウト（#402 の主因）・接続断など。ここで握りつぶすと
                // 「なぜか送られない」だけが残るので、分類して呼び出し元へ返す。
                log::warn!("[stat.ink] 通信エラー: {e}");
                return Err(classified_upload_error(None, format!("stat.ink 通信エラー: {e}")));
            }
        }
    }

    log::info!("[stat.ink] {} 件アップロード完了 (対象 {} 件)", uploaded, battles.len());
    Ok(uploaded)
}

// ---------------------------------------------------------------------------
// screen_name 逆引き（既存バトルから）
// ---------------------------------------------------------------------------

/// 既存のアップロード済みバトル 1 件を使い、stat.ink から自分の screen_name を取得する。
/// `GET /api/v3/battle/<uuid>` のレスポンス JSON の `user.screen_name` を読む。
/// 該当バトルが無い場合・API エラー時は `Ok(None)`。
pub async fn fetch_screen_name(
    pool: &crate::db::DbPool,
    client: &Client,
    api_key: &str,
) -> Result<Option<String>, String> {
    if api_key.is_empty() {
        return Ok(None);
    }
    let uploaded = crate::db::get_battles_uploaded(pool).await?;
    let Some((_, statink_uuid)) = uploaded.first() else {
        return Ok(None);
    };

    let url = format!("https://stat.ink/api/v3/battle/{statink_uuid}");
    let resp = client
        .get(&url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .map_err(|e| format!("stat.ink 通信エラー: {e}"))?;

    if !resp.status().is_success() {
        log::warn!("[stat.ink] screen_name 取得失敗: status={}", resp.status());
        return Ok(None);
    }

    let body: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(body.pointer("/user/screen_name").and_then(|v| v.as_str()).map(|s| s.to_string()))
}

// ---------------------------------------------------------------------------
// 削除
// ---------------------------------------------------------------------------

/// stat.ink にアップロード済みのバトルを全件削除し、DB の statink_uuid をリセットする。
/// 返り値: 削除成功件数。
pub async fn delete_all_uploaded_battles(
    pool: &crate::db::DbPool,
    client: &Client,
    api_key: &str,
) -> Result<usize, String> {
    if api_key.is_empty() {
        return Err("STATINK_NO_API_KEY: stat.ink API キーが設定されていません".to_string());
    }

    let battles = crate::db::get_battles_uploaded(pool).await?;
    if battles.is_empty() {
        return Ok(0);
    }

    let mut deleted = 0usize;

    for (battle_id, statink_uuid) in &battles {
        let url = format!("https://stat.ink/api/v3/battle/{statink_uuid}");
        let resp = client
            .delete(&url)
            .header("Authorization", format!("Bearer {api_key}"))
            .header("User-Agent", USER_AGENT)
            .send()
            .await;

        match resp {
            Ok(r) if r.status().as_u16() == 204 => {
                crate::db::reset_statink_uuid(pool, battle_id).await?;
                deleted += 1;
            }
            Ok(r) if r.status().as_u16() == 404 => {
                // stat.ink 上にない（手動で削除済みなど）→ DB のみリセット
                crate::db::reset_statink_uuid(pool, battle_id).await?;
                deleted += 1;
            }
            Ok(r) => {
                let status = r.status();
                let body = r.text().await.unwrap_or_default();
                log::warn!("[stat.ink] 削除失敗: uuid={statink_uuid} status={status} body={}", &body[..body.len().min(200)]);
            }
            Err(e) => {
                log::warn!("[stat.ink] 削除通信エラー: {e}");
                break;
            }
        }
    }

    log::info!("[stat.ink] {} 件削除完了 (対象 {} 件)", deleted, battles.len());
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;

    mod version {
        include!("statink_version.rs");

        /// リリースビルド（版が数字だけ）は数字の版だけを名乗る（#904）。
        #[test]
        fn release_build_is_plain_version() {
            assert_eq!(statink_version("1", "0", "0", "", Some("c0d78c3")), "v1.0.0");
        }

        /// 開発ビルドは `-dev` とコミット ID を付ける。コミット ID が無ければ `-dev` まで（#904）。
        #[test]
        fn dev_build_has_prerelease_and_sha() {
            assert_eq!(statink_version("1", "0", "0", "dev", Some("c0d78c3")), "v1.0.0-dev+c0d78c3");
            assert_eq!(statink_version("1", "0", "0", "dev", None), "v1.0.0-dev");
            assert_eq!(statink_version("1", "0", "0", "dev", Some("")), "v1.0.0-dev");
        }
    }

    mod app_version {
        include!("app_version.rs");

        /// いちばん新しい正式版のタグの次のマイナーを名乗る。RC と旧タグは数えない（#960）。
        #[test]
        fn next_dev_base_follows_latest_release_tag() {
            let tags = "chartoon-v0.9.0\nsplabo-v1.0.0\nsplabo-v1.10.0\nsplabo-v1.2.0\nsplabo-v1.11.0-rc.1\nv2.0.0\n";
            assert_eq!(next_dev_base(tags), Some((1, 11, 0)));
        }

        /// 緊急リリース（パッチ）のあとも、次の定期リリースの版を名乗る（#960）。
        #[test]
        fn patch_release_keeps_next_minor() {
            assert_eq!(next_dev_base("splabo-v1.2.0\nsplabo-v1.2.1\n"), Some((1, 3, 0)));
        }

        /// タグが無い・読めないときは決めない（Cargo.toml の版のまま）（#960）。
        #[test]
        fn no_release_tag_gives_none() {
            assert_eq!(next_dev_base(""), None);
            assert_eq!(next_dev_base("splabo-v1.2\nsplabo-v1.2.0.1\nsplabo-vx.y.z\n"), None);
        }

        /// テスト用の空のディレクトリ（テストごとに別の場所）。
        fn scratch(name: &str) -> std::path::PathBuf {
            let dir = std::env::temp_dir().join(format!("splabo-gitfiles-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        fn write(path: &std::path::Path, text: &str) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        const SHA_A: &str = "2fe7674aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        const SHA_B: &str = "d2081eebbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

        /// `git` が無くても、タグ（ばらの ref と packed-refs）と HEAD のコミットを `.git` から読める（#964）。
        #[test]
        fn git_files_reads_tags_and_head() {
            let root = scratch("plain");
            let git = root.join(".git");
            write(&git.join("HEAD"), "ref: refs/heads/develop\n");
            write(&git.join("refs/heads/develop"), &format!("{SHA_A}\n"));
            write(&git.join("refs/tags/splabo-v1.2.0"), &format!("{SHA_B}\n"));
            write(
                &git.join("packed-refs"),
                &format!("# pack-refs with: peeled fully-peeled sorted\n{SHA_B} refs/tags/splabo-v1.1.0\n^{SHA_A}\n{SHA_B} refs/heads/main\n"),
            );
            let app = root.join("app/src-tauri");
            std::fs::create_dir_all(&app).unwrap();

            let files = GitFiles::find(&app).expect(".git を見つける");
            assert_eq!(next_dev_base(&files.tag_names()), Some((1, 3, 0)));
            assert_eq!(files.head_short_sha().as_deref(), Some("2fe7674"));
            let watched = files.watch_paths();
            assert_eq!(watched.len(), 4, "{watched:?}");
            let _ = std::fs::remove_dir_all(&root);
        }

        /// ブランチが packed-refs にしか無い・detached HEAD でもコミット ID を読める（#964）。
        #[test]
        fn git_files_packed_branch_and_detached_head() {
            let root = scratch("packed");
            let git = root.join(".git");
            write(&git.join("HEAD"), "ref: refs/heads/develop\n");
            write(&git.join("packed-refs"), &format!("{SHA_B} refs/heads/develop\n"));
            let files = GitFiles::find(&root).unwrap();
            assert_eq!(files.head_short_sha().as_deref(), Some("d2081ee"));
            assert_eq!(files.tag_names(), "");

            write(&git.join("HEAD"), &format!("{SHA_A}\n"));
            assert_eq!(files.head_short_sha().as_deref(), Some("2fe7674"));
            assert_eq!(files.head_ref(), None);
            let _ = std::fs::remove_dir_all(&root);
        }

        /// worktree では `.git` が `gitdir:` ファイルで、タグとブランチは `commondir` の先にある（#964）。
        #[test]
        fn git_files_worktree_uses_commondir() {
            let root = scratch("worktree");
            let main_git = root.join("main/.git");
            write(&main_git.join("refs/tags/splabo-v1.2.0"), &format!("{SHA_B}\n"));
            write(&main_git.join("refs/heads/feature/x"), &format!("{SHA_A}\n"));
            let wt_git = main_git.join("worktrees/x");
            write(&wt_git.join("HEAD"), "ref: refs/heads/feature/x\n");
            write(&wt_git.join("commondir"), "../..\n");
            write(&root.join("wt/.git"), "gitdir: ../main/.git/worktrees/x\n");

            let files = GitFiles::find(&root.join("wt")).unwrap();
            assert_eq!(next_dev_base(&files.tag_names()), Some((1, 3, 0)));
            assert_eq!(files.head_short_sha().as_deref(), Some("2fe7674"));
            let _ = std::fs::remove_dir_all(&root);
        }

        /// `.git` が無ければ何も返さない（Cargo.toml の版のまま）（#964）。
        #[test]
        fn git_files_none_without_repo() {
            let root = scratch("none");
            // 一時ディレクトリの上のどこかに .git があると見つかってしまうので、見つかったときは場所だけ確かめる。
            match GitFiles::find(&root) {
                None => {}
                Some(files) => assert!(!files.git_dir.starts_with(&root)),
            }
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    /// 今のビルドが名乗る版は、アプリの版（`SPLABO_VERSION`）から作られ、User-Agent にも同じ版が入る（#904・#960）。
    #[test]
    fn statink_version_matches_package_version() {
        let pre = env!("CARGO_PKG_VERSION_PRE");
        let base = format!("v{}", env!("SPLABO_VERSION"));
        if pre.is_empty() {
            assert_eq!(AGENT_VERSION, base);
        } else {
            assert!(AGENT_VERSION == base || AGENT_VERSION.starts_with(&format!("{base}+")), "got {AGENT_VERSION}");
        }
        assert!(AGENT_VERSION.len() <= 255);
        assert!(USER_AGENT.ends_with(AGENT_VERSION));
    }

    /// 5xx（stat.ink 側の不調）は UPSTREAM_UNAVAILABLE プリフィクスが付く（#402）。
    #[test]
    fn upload_error_5xx_is_upstream() {
        let e = classified_upload_error(Some(503), "stat.ink アップロード失敗 (status=503)");
        assert!(e.starts_with("UPSTREAM_UNAVAILABLE: "), "got {e}");
    }

    /// 401/403（API キー無効）は AUTH_EXPIRED プリフィクスが付く（#402）。
    #[test]
    fn upload_error_401_is_auth() {
        let e = classified_upload_error(Some(401), "stat.ink アップロード失敗 (status=401)");
        assert!(e.starts_with("AUTH_EXPIRED: "), "got {e}");
    }

    /// タイムアウト等の通信エラー文言は NETWORK に分類される（#402）。
    /// reqwest のタイムアウトは Display に "timed out" を含むので拾える。
    #[test]
    fn upload_error_timeout_is_network() {
        let e = classified_upload_error(None, "stat.ink 通信エラー: operation timed out");
        assert!(e.starts_with("NETWORK: "), "got {e}");
    }

    /// 分類できないものはプリフィクス無しで詳細のみ（#402）。
    #[test]
    fn upload_error_unknown_has_no_prefix() {
        let e = classified_upload_error(Some(422), "個別バトルの検証エラー");
        assert_eq!(e, "個別バトルの検証エラー");
    }

    #[test]
    fn parse_udemae_s_plus_zero() {
        assert_eq!(parse_udemae("S+0"),  ("s+".to_string(), Some(0)));
        assert_eq!(parse_udemae("S+12"), ("s+".to_string(), Some(12)));
    }

    #[test]
    fn parse_udemae_without_number() {
        assert_eq!(parse_udemae("S"),  ("s".to_string(),  None));
        assert_eq!(parse_udemae("A+"), ("a+".to_string(), None));
        assert_eq!(parse_udemae("C-"), ("c-".to_string(), None));
    }

    #[test]
    fn parse_udemae_lowercase_input() {
        assert_eq!(parse_udemae("s+0"), ("s+".to_string(), Some(0)));
    }

    /// 詳細に udemae が無いときは列の値で補い、rank_before として送られる（#912）。
    #[test]
    fn udemae_from_column_reaches_rank_before() {
        let mut detail = serde_json::json!({
            "id": "VnNIaXN0b3J5RGV0YWlsLXUtYTpCQU5LQVJBOjIwMjYxMTA5VDE0MjMzMl94",
            "vsMode": { "mode": "BANKARA" },
            "bankaraMatch": { "mode": "CHALLENGE" }
        });
        fill_udemae_from_column(&mut detail, Some("S+15"));
        assert_eq!(detail["udemae"], "S+15");

        let parent = serde_json::json!({ "udemaeAfter": "S+16", "isPromo": false });
        let payload = build_payload(&detail, Some(&parent));
        assert_eq!(payload["rank_before"], "s+");
        assert_eq!(payload["rank_before_s_plus"], 15);
        assert_eq!(payload["rank_after_s_plus"], 16);
    }

    /// 詳細に udemae があればそちらを優先する。列が空なら何もしない。
    #[test]
    fn udemae_from_column_keeps_detail_value() {
        let mut detail = serde_json::json!({ "udemae": "A+" });
        fill_udemae_from_column(&mut detail, Some("S+15"));
        assert_eq!(detail["udemae"], "A+");

        let mut empty = serde_json::json!({});
        fill_udemae_from_column(&mut empty, None);
        fill_udemae_from_column(&mut empty, Some(""));
        assert!(empty.get("udemae").is_none());
    }
}
