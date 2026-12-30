<!--
  X の告知文（#961）。リリース準備 PR で、その版の文面に書き換える。
  Publish すると、version がその版と合っていれば ## ja と ## en の 2 つがそのまま Slack に届く。
  合っていなければ CHANGELOG から日本語だけ組んだ文面になる。

  - 加重 280 字まで（ASCII と改行は 1、それ以外は 2）。URL は入れない
  - 必ず入れる: 「SpLabo vX.Y.Z」・誘導文・ハッシュタグ（日本語は「ダウンロードはプロフィールからどうぞ。」と
    #スプラトゥーン3 #Splatoon3 #SpLabo、英語は「Download link in profile.」と #Splatoon3 #SpLabo）
  - 確かめ方: node .github/scripts/x_post_file.mjs check（CI でも走る）
  - このコメントは投稿に入らない
-->

version: 1.2.0

## ja

SpLabo v1.2.0 をリリースしました。

更新内容
・プライベートマッチのバトルも取得
・バトル詳細にイベントパワー
・X パワーなどを 1 戦ごとの推移で

プラベで使った感想やレビューを募集中です。

ダウンロードはプロフィールからどうぞ。

#スプラトゥーン3 #Splatoon3 #SpLabo

## en

SpLabo v1.2.0 is out.

What's new
・Private Battles are now fetched
・Event Power in battle details
・X Power etc. per battle in charts

Tried it in Private Battles? Feedback and reviews welcome!

Download link in profile.

#Splatoon3 #SpLabo
