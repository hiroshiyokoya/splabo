#!/usr/bin/env node
// X の告知文を `.github/x-post.md` から読む（#961）。
//
// リリース準備 PR で、その版の日本語と英語の投稿文を `.github/x-post.md` に書く。
// Publish 後のワークフロー（x-release-slack.yml）は、版が合っていればこのファイルの 2 つを
// そのまま Slack に流す。合っていなければ今までどおり CHANGELOG から日本語だけ組む
// （x_release_post.py）。
//
//   node x_post_file.mjs check  --file .github/x-post.md
//       書式と文字数を確かめる（CI・準備 PR の時点で分かるように）。版は問わない
//   node x_post_file.mjs render --file .github/x-post.md --version 1.2.0 --out-dir .
//       x_post_ja.txt / x_post_en.txt を書く。版が合わなければ終了コード 3（呼び出し側が CHANGELOG に戻す）
//   node x_post_file.mjs --self-test
//
// 文字数の数え方は x_release_post.py の tweet_weight() と同じ（ASCII などは 1、それ以外は 2、
// 改行は 1）。投稿本文に URL は入れない。

import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

export const MAX_WEIGHT = 280

/** 言語ごとの決まった文言。投稿に必ず入れる。 */
export const FIXED = {
  ja: {
    cta: 'ダウンロードはプロフィールからどうぞ。',
    hashtags: '#スプラトゥーン3 #Splatoon3 #SpLabo',
  },
  en: {
    cta: 'Download link in profile.',
    hashtags: '#Splatoon3 #SpLabo',
  },
}

const URL_RE = /https?:\/\/\S+/

/** X の加重文字数（x_release_post.py の tweet_weight と同じ）。 */
export function tweetWeight(text) {
  let n = 0
  for (const ch of text) {
    if (ch === '\n' || ch === '\r') {
      n += 1
      continue
    }
    n += ch.codePointAt(0) > 0x10ff ? 2 : 1
  }
  return n
}

/**
 * `.github/x-post.md` を読む。
 *
 * - `version: 1.2.0` の行で版を書く
 * - `## ja` と `## en` の見出しの下に、それぞれの投稿文をそのまま書く
 * - `<!-- -->` のコメントは投稿に入らない
 */
export function parsePostFile(src) {
  const text = src.replace(/\r\n?/g, '\n').replace(/<!--[\s\S]*?-->/g, '')
  const version = (text.match(/^version:\s*(\S+)\s*$/m) || [])[1] ?? null
  const posts = {}
  let lang = null
  let buf = []
  const flush = () => {
    if (lang) posts[lang] = buf.join('\n').trim()
  }
  for (const line of text.split('\n')) {
    const m = line.match(/^## (ja|en)\s*$/)
    if (m) {
      flush()
      lang = m[1]
      buf = []
      continue
    }
    if (lang) buf.push(line)
  }
  flush()
  return { version, posts }
}

/** 投稿できない形が残っていたら理由を返す（空なら問題なし）。 */
export function postIssues(parsed) {
  const issues = []
  const { version, posts } = parsed
  if (!version) issues.push('`version: X.Y.Z` の行が無い')
  for (const lang of ['ja', 'en']) {
    const post = posts[lang]
    if (!post) {
      issues.push(`## ${lang} の投稿文が無い`)
      continue
    }
    const w = tweetWeight(post)
    if (w > MAX_WEIGHT) issues.push(`${lang}: 加重 ${w} > ${MAX_WEIGHT}`)
    if (version && !post.includes(`SpLabo v${version}`)) issues.push(`${lang}: 「SpLabo v${version}」が無い`)
    if (!post.includes(FIXED[lang].cta)) issues.push(`${lang}: 誘導文「${FIXED[lang].cta}」が無い`)
    if (!post.includes(FIXED[lang].hashtags)) issues.push(`${lang}: ハッシュタグ「${FIXED[lang].hashtags}」が無い`)
    if (URL_RE.test(post)) issues.push(`${lang}: URL が入っている`)
    if (post.includes('**') || /\bQuery\b|\w+Query\b/.test(post)) issues.push(`${lang}: マークアップか Query 名が残っている`)
  }
  return issues
}

function selfTest() {
  const good = `<!-- コメントは投稿に入らない -->
version: 1.2.0

## ja

SpLabo v1.2.0 をリリースしました。

更新内容
・プライベートマッチのバトルも取得

ダウンロードはプロフィールからどうぞ。

#スプラトゥーン3 #Splatoon3 #SpLabo

## en

SpLabo v1.2.0 is out.

What's new
・Private Battles are now fetched

Download link in profile.

#Splatoon3 #SpLabo
`
  const parsed = parsePostFile(good)
  assert(parsed.version === '1.2.0', 'version')
  assert(parsed.posts.ja.startsWith('SpLabo v1.2.0 をリリースしました。'), 'ja start')
  assert(parsed.posts.ja.endsWith('#スプラトゥーン3 #Splatoon3 #SpLabo'), 'ja end')
  assert(parsed.posts.en.startsWith('SpLabo v1.2.0 is out.'), 'en start')
  assert(!parsed.posts.ja.includes('コメント'), 'comment dropped')
  assert(postIssues(parsed).length === 0, 'good has no issues: ' + postIssues(parsed).join('; '))
  assert(parsePostFile(good.replace(/\n/g, '\r\n')).posts.en === parsed.posts.en, 'CRLF')

  // 加重: ASCII と改行は 1、日本語は 2
  assert(tweetWeight('ab\nc') === 4, 'weight ascii')
  assert(tweetWeight('あい') === 4, 'weight ja')

  const long = good.replace('・Private Battles are now fetched', '・' + 'x'.repeat(260))
  assert(postIssues(parsePostFile(long)).some((s) => s.startsWith('en: 加重')), 'too long')
  const noTag = good.replace('#Splatoon3 #SpLabo\n', '\n')
  assert(postIssues(parsePostFile(noTag)).some((s) => s.includes('ハッシュタグ')), 'hashtags')
  const url = good.replace('・Private Battles are now fetched', '・See https://example.com')
  assert(postIssues(parsePostFile(url)).some((s) => s.includes('URL')), 'url')
  const wrongVer = good.replace('SpLabo v1.2.0 is out.', 'SpLabo v1.1.0 is out.')
  assert(postIssues(parsePostFile(wrongVer)).some((s) => s.startsWith('en: 「SpLabo v1.2.0」')), 'version in post')
  const noEn = good.split('## en')[0]
  assert(postIssues(parsePostFile(noEn)).some((s) => s.includes('## en')), 'missing en')
  assert(postIssues(parsePostFile('## ja\nx\n')).some((s) => s.includes('version')), 'missing version')
  console.log('self-test ok')
}

function assert(cond, msg) {
  if (!cond) throw new Error('self-test failed: ' + msg)
}

function arg(name) {
  const i = process.argv.indexOf(name)
  return i >= 0 ? process.argv[i + 1] : undefined
}

function main() {
  if (process.argv.includes('--self-test')) {
    selfTest()
    return 0
  }
  const cmd = process.argv[2]
  const file = arg('--file') ?? '.github/x-post.md'
  const parsed = parsePostFile(readFileSync(file, 'utf8'))
  const issues = postIssues(parsed)
  if (cmd === 'check') {
    if (issues.length) {
      console.error(`${file} に直すところがあります:\n- ` + issues.join('\n- '))
      return 1
    }
    for (const lang of ['ja', 'en']) console.log(`${lang}: 加重 ${tweetWeight(parsed.posts[lang])} / ${MAX_WEIGHT}`)
    console.log(`${file} ok（v${parsed.version}）`)
    return 0
  }
  if (cmd === 'render') {
    const version = (arg('--version') ?? '').replace(/^splabo-v/, '')
    if (parsed.version !== version) {
      console.error(`${file} は v${parsed.version} 用（今回は v${version}）。CHANGELOG から組みます`)
      return 3
    }
    if (issues.length) {
      console.error(`${file} に直すところがあります:\n- ` + issues.join('\n- '))
      return 1
    }
    const outDir = arg('--out-dir') ?? '.'
    mkdirSync(outDir, { recursive: true })
    for (const lang of ['ja', 'en']) writeFileSync(join(outDir, `x_post_${lang}.txt`), parsed.posts[lang])
    return 0
  }
  console.error('使い方: x_post_file.mjs check|render [--file F] [--version V] [--out-dir D] | --self-test')
  return 2
}

process.exitCode = main()
