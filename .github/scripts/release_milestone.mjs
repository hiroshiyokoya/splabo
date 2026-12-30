#!/usr/bin/env node
// リリースを Publish したら、マイルストーンを次の版に切り替える（#962）。
//
// 出した版 vX.Y.Z のマイルストーンが開いていれば:
//   1. 次の版 vX.(Y+1).0 を作る（もうあれば使う）。締め日は出した版の 1 か月後
//   2. 開いたまま残っているイシュー・PR を次の版へ移す
//   3. 出した版のマイルストーンを閉じる
// 該当するマイルストーンが無い・閉じている（緊急リリースなど）ときは何もしない。
// 次の版のテーマの見直しと、トラッキング #15 の更新は手で続ける。
//
//   GITHUB_TOKEN=... node release_milestone.mjs --repo owner/name --tag splabo-v1.3.0 [--dry-run]
//   node release_milestone.mjs --self-test
//
// 結果は標準出力と、あれば $GITHUB_STEP_SUMMARY に書く。

import { appendFileSync } from 'node:fs'

const API = 'https://api.github.com'

/** `splabo-v1.2.0` → `{ major: 1, minor: 2, patch: 0 }`。RC など数字だけでない版は null。 */
export function parseReleaseTag(tag) {
  const m = /^(?:splabo-)?v(\d+)\.(\d+)\.(\d+)$/.exec(tag ?? '')
  if (!m) return null
  return { major: Number(m[1]), minor: Number(m[2]), patch: Number(m[3]) }
}

/** 次の定期リリースのマイルストーン名（1.2.0 → v1.3.0）。 */
export function nextMilestoneTitle(v) {
  return `v${v.major}.${v.minor + 1}.0`
}

/**
 * 締め日を 1 か月先にする（`2027-01-01T00:00:00Z` → `2027-02-01`）。月末は丸める（1/31 → 2/28）。
 * 締め日が無ければ null。
 */
export function addOneMonth(dueOn) {
  if (!dueOn) return null
  const [y, m, d] = dueOn.slice(0, 10).split('-').map(Number)
  const ny = m === 12 ? y + 1 : y
  const nm = m === 12 ? 1 : m + 1
  const last = new Date(Date.UTC(ny, nm, 0)).getUTCDate()
  const day = Math.min(d, last)
  return `${ny}-${String(nm).padStart(2, '0')}-${String(day).padStart(2, '0')}`
}

/**
 * GitHub に渡す締め日。日付の 00:00Z を渡すと前日になって保存されることがあったので、
 * その日の 12:00Z で渡す（保存されるのはその日の 00:00Z）。
 */
export function dueOnParam(date) {
  return date ? `${date}T12:00:00Z` : undefined
}

/** 切り替えの段取りを決める（GitHub は触らない）。 */
export function planSwitch({ tag, milestones }) {
  const v = parseReleaseTag(tag)
  if (!v) return { skip: `${tag} は数字だけの版ではない` }
  const title = `v${v.major}.${v.minor}.${v.patch}`
  const current = milestones.find((m) => m.title === title)
  if (!current) return { skip: `マイルストーン ${title} が無い（緊急リリースなど）` }
  if (current.state !== 'open') return { skip: `マイルストーン ${title} はもう閉じている` }
  const nextTitle = nextMilestoneTitle(v)
  const next = milestones.find((m) => m.title === nextTitle) ?? null
  return {
    current,
    nextTitle,
    next,
    create: next
      ? null
      : {
          title: nextTitle,
          due_on: dueOnParam(addOneMonth(current.due_on)),
          description: `テーマ: 未定（${title} から持ち越したものを含む）`,
        },
  }
}

async function gh(token, method, path, body) {
  const res = await fetch(API + path, {
    method,
    headers: {
      Authorization: `Bearer ${token}`,
      Accept: 'application/vnd.github+json',
      'X-GitHub-Api-Version': '2022-11-28',
      'User-Agent': 'splabo-release-milestone',
      ...(body ? { 'Content-Type': 'application/json' } : {}),
    },
    body: body ? JSON.stringify(body) : undefined,
  })
  if (!res.ok) throw new Error(`${method} ${path}: ${res.status} ${await res.text()}`)
  return res.status === 204 ? null : res.json()
}

/** ページをたどって全部取る。 */
async function ghAll(token, path) {
  const out = []
  for (let page = 1; ; page++) {
    const sep = path.includes('?') ? '&' : '?'
    const items = await gh(token, 'GET', `${path}${sep}per_page=100&page=${page}`)
    out.push(...items)
    if (items.length < 100) return out
  }
}

async function run({ repo, tag, dryRun, token }) {
  const log = []
  const say = (line) => {
    log.push(line)
    console.log(line)
  }
  const milestones = await ghAll(token, `/repos/${repo}/milestones?state=all`)
  const plan = planSwitch({ tag, milestones })
  if (plan.skip) {
    say(`何もしません: ${plan.skip}`)
    return log
  }
  const { current } = plan
  const prefix = dryRun ? '（試し）' : ''
  let next = plan.next
  if (next) {
    say(`${prefix}次の版 ${next.title} はもうあるので使います（${next.state}）`)
  } else {
    say(`${prefix}次の版 ${plan.create.title} を作ります（締め日 ${plan.create.due_on?.slice(0, 10) ?? 'なし'}）`)
    next = dryRun ? { number: '(new)', title: plan.create.title } : await gh(token, 'POST', `/repos/${repo}/milestones`, plan.create)
  }
  const open = await ghAll(token, `/repos/${repo}/issues?milestone=${current.number}&state=open`)
  for (const item of open) {
    say(`${prefix}#${item.number} ${item.title} → ${next.title}`)
    if (!dryRun) await gh(token, 'PATCH', `/repos/${repo}/issues/${item.number}`, { milestone: next.number })
  }
  if (open.length === 0) say(`${current.title} に残っているものはありません`)
  say(`${prefix}${current.title} を閉じます`)
  if (!dryRun) await gh(token, 'PATCH', `/repos/${repo}/milestones/${current.number}`, { state: 'closed' })
  say('次の版のテーマ（説明）の見直しと、トラッキング #15 の更新は手で続けてください')
  return log
}

function selfTest() {
  const eq = (a, b, msg) => {
    if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`self-test failed: ${msg}: ${JSON.stringify(a)} != ${JSON.stringify(b)}`)
  }
  eq(parseReleaseTag('splabo-v1.2.0'), { major: 1, minor: 2, patch: 0 }, 'parse')
  eq(parseReleaseTag('splabo-v1.2.0-rc.1'), null, 'rc')
  eq(parseReleaseTag('chartoon-v0.9.0'), null, 'old tag')
  eq(nextMilestoneTitle({ major: 1, minor: 9, patch: 0 }), 'v1.10.0', 'next title')
  eq(addOneMonth('2027-01-01T00:00:00Z'), '2027-02-01', 'month')
  eq(addOneMonth('2026-12-01T00:00:00Z'), '2027-01-01', 'year wrap')
  eq(addOneMonth('2027-01-31T00:00:00Z'), '2027-02-28', 'clamp')
  eq(addOneMonth(null), null, 'no due')
  eq(dueOnParam('2027-02-01'), '2027-02-01T12:00:00Z', 'due param')

  const ms = [
    { number: 45, title: 'v1.2.0', state: 'open', due_on: '2027-01-01T00:00:00Z' },
    { number: 40, title: 'バックログ', state: 'open', due_on: null },
  ]
  const plan = planSwitch({ tag: 'splabo-v1.2.0', milestones: ms })
  eq(plan.current.number, 45, 'current')
  eq(plan.create, { title: 'v1.3.0', due_on: '2027-02-01T12:00:00Z', description: 'テーマ: 未定（v1.2.0 から持ち越したものを含む）' }, 'create')
  const reuse = planSwitch({ tag: 'splabo-v1.2.0', milestones: [...ms, { number: 46, title: 'v1.3.0', state: 'open' }] })
  eq([reuse.next.number, reuse.create], [46, null], 'reuse next')
  eq(typeof planSwitch({ tag: 'splabo-v1.2.1', milestones: ms }).skip, 'string', 'patch release skips')
  eq(typeof planSwitch({ tag: 'splabo-v1.2.0', milestones: [{ ...ms[0], state: 'closed' }] }).skip, 'string', 'closed skips')
  eq(typeof planSwitch({ tag: 'splabo-v1.3.0-rc.1', milestones: ms }).skip, 'string', 'rc skips')
  console.log('self-test ok')
}

function arg(name) {
  const i = process.argv.indexOf(name)
  return i >= 0 ? process.argv[i + 1] : undefined
}

async function main() {
  if (process.argv.includes('--self-test')) {
    selfTest()
    return 0
  }
  const repo = arg('--repo') ?? process.env.GITHUB_REPOSITORY
  const tag = arg('--tag')
  const token = process.env.GITHUB_TOKEN ?? process.env.GH_TOKEN
  if (!repo || !tag || !token) {
    console.error('使い方: GITHUB_TOKEN=... release_milestone.mjs --repo owner/name --tag splabo-vX.Y.Z [--dry-run]')
    return 2
  }
  const log = await run({ repo, tag, dryRun: process.argv.includes('--dry-run'), token })
  if (process.env.GITHUB_STEP_SUMMARY) {
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, `## マイルストーンの切り替え（${tag}）\n\n` + log.map((l) => `- ${l}`).join('\n') + '\n')
  }
  return 0
}

main().then(
  (code) => {
    process.exitCode = code
  },
  (e) => {
    console.error(e.message ?? e)
    process.exitCode = 1
  },
)
