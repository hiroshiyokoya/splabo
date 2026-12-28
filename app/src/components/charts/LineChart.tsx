import {
  LineChart as RLineChart, Line, XAxis, YAxis, CartesianGrid, ResponsiveContainer, Tooltip,
} from 'recharts'
import i18n from '../../i18n'
import type { GroupedStatsRow, MetricKey, GroupByKey, AxisGroup, PowerSeries } from '../../types'
import {
  METRIC_LABELS, AXIS_GROUP_LABELS, getMetric, formatMetric, axisGroupOf, winCountTooltipText,
  SCATTER_WIN_COUNT_METRICS, X_POWER_METRIC_RULE, isPowerMetric,
} from '../../types'
import { buildTimeSeries, bucketKeyOf, bucketKeyContaining, formatTickDate, formatBucketLabel, type TimeSeriesSlot } from '../../utils/timeBuckets'

/**
 * 線の色（#436, #914）。テーマごとの `--line-1`〜`--line-8`（appSettings.ts）。
 * 先頭 4 本（X パワーの 4 ルールなど）は、どの組み合わせでも見分けやすい色にしてある。
 * 線が 1 本だけのときは、これまでどおり accent を使う。
 */
const LINE_COLORS = Array.from({ length: 8 }, (_, i) => `var(--line-${i + 1})`)

/**
 * 線 1 本分。ふつうはメトリクス 1 つが 1 本だが、ブキチャレパワーはブキごとに 1 本ずつ出る（#914）。
 */
type LineSeries = {
  id:     string
  metric: MetricKey
  label:  string
  color:  string
  /** パワーの推移は値が無い期間をまたいで線をつなぐ（#914）。ほかは切る。 */
  connect: boolean
  value:  (row: GroupedStatsRow | null, key: string) => number | null
  /** パワーの点のキー → シーズン名（#935）。シーズンが変わるところで線を切る。パワー以外は無い。 */
  seasonOf?: Map<string, string>
}

/** チャートデータ 1 点分（Tooltip の payload から取り出す元データ）。 */
type LinePoint = {
  /** X 軸の値。期間でまとめるときは期間の始まりの時刻、1 戦ごと（#935）は試合の順番 */
  t:      number
  /** 期間のキー。1 戦ごとは試合の played_at */
  key:    string
  label:  string
  row:    GroupedStatsRow | null
  values: Record<string, number | null>
}

/** 1 戦ごと（#935）の点の日時。played_at は UTC なので、端末の時刻で出す。 */
function formatBattleTime(playedAt: string): string {
  const d = new Date(playedAt)
  return `${d.getMonth() + 1}/${d.getDate()} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}

const DAY_MS = 24 * 60 * 60 * 1000

/** `YYYY-MM-DD` のスプラの日の始まり（UTC 0 時 = 日本時間 9 時）の時刻。 */
function dayStartMs(date: string): number {
  return Date.parse(`${date}T00:00:00Z`)
}

/**
 * 1 戦ごと（#937）の点の X。その日（スプラの日）の試合を、日の幅いっぱいに時刻の順で等間隔に並べる。
 * 実際の時刻のままだと、2 時間遊んでもシーズンの横軸では 1 本の縦線に重なって読めない。
 * `points` は played_at の昇順。
 */
function spreadInDay<T extends { key: string }>(points: T[]): (T & { t: number })[] {
  const day = (p: T) => p.key.slice(0, 10)
  const countOf = new Map<string, number>()
  for (const p of points) countOf.set(day(p), (countOf.get(day(p)) ?? 0) + 1)
  const seen = new Map<string, number>()
  return points.map(p => {
    const d = day(p)
    const i = seen.get(d) ?? 0
    seen.set(d, i + 1)
    return { ...p, t: dayStartMs(d) + ((i + 0.5) / countOf.get(d)!) * DAY_MS }
  })
}

/**
 * 1 戦ごと（#935, #937）の X 軸の目盛。スプラの日の始まりに置き、8 本以下に間引く。
 * 横軸は実際の日時なので、Recharts に任せると半端な時刻に目盛が立つ。
 */
function dayTicks(lo: number, hi: number): number[] {
  const first = Math.ceil(lo / DAY_MS) * DAY_MS
  const days = Math.floor((hi - first) / DAY_MS) + 1
  if (days <= 0) return []
  const step = Math.ceil(days / 8)
  const ticks: number[] = []
  for (let t = first; t <= hi; t += step * DAY_MS) ticks.push(t)
  return ticks
}

/** 線をシーズンごとに分けたときの 1 本ぶん（#935）。シーズンが無い線は 1 本のまま。 */
function seasonSegments(s: LineSeries, points: LinePoint[]): (string | null)[] {
  if (!s.seasonOf) return [null]
  const seasons: string[] = []
  for (const p of points) {
    if (p.values[s.id] === null) continue
    const season = s.seasonOf.get(p.key) ?? ''
    if (!seasons.includes(season)) seasons.push(season)
  }
  return seasons.length > 0 ? seasons : [null]
}

/** ブキチャレパワーの線のブキ名。英語のときは英語名があれば使う。 */
function weaponLabel(w: PowerSeries['weapons'][number]): string {
  return i18n.language.startsWith('en') ? (w.name_en ?? w.name) : w.name
}

/**
 * メトリクスの並びから線を作る。ブキチャレパワーは、`power.weapons` の並び（使った回数が多い順）に 1 本ずつ。
 * 色は線の並びで順に割り当てる。
 */
function buildSeries(metrics: MetricKey[], power: PowerSeries | null | undefined): LineSeries[] {
  const out: Omit<LineSeries, 'color'>[] = []
  for (const m of metrics) {
    if (m === 'weapon_power') {
      if (!power) continue
      const multi = metrics.length > 1
      for (const w of power.weapons) {
        const pts = power.weapon_power.filter(p => p.series === w.key)
        const byKey = new Map(pts.map(p => [p.key, p.value]))
        out.push({
          id: `weapon_power:${w.key}`,
          metric: m,
          // ほかのメトリクスと並ぶときは、何の線か分かるように名前を添える
          label: multi ? `${METRIC_LABELS[m]} ${weaponLabel(w)}` : weaponLabel(w),
          connect: true,
          value: (_row, key) => byKey.get(key) ?? null,
          seasonOf: new Map(pts.map(p => [p.key, p.season])),
        })
      }
    } else if (isPowerMetric(m)) {
      // イベントパワー（#956）は 1 本。season に開催回が入っているので、開催回ごとに切れる。
      const pts = m === 'event_power'
        ? (power?.event_power ?? [])
        : (power?.x_power ?? []).filter(p => p.series === X_POWER_METRIC_RULE[m])
      const byKey = new Map(pts.map(p => [p.key, p.value]))
      out.push({
        id: m, metric: m, label: METRIC_LABELS[m], connect: true,
        value: (_row, key) => byKey.get(key) ?? null,
        seasonOf: new Map(pts.map(p => [p.key, p.season])),
      })
    } else {
      out.push({ id: m, metric: m, label: METRIC_LABELS[m], connect: false, value: row => (row ? getMetric(row, m) : null) })
    }
  }
  if (out.length === 1) return [{ ...out[0], color: 'var(--accent)' }]
  return out.map((s, i) => ({ ...s, color: LINE_COLORS[i % LINE_COLORS.length] }))
}

/**
 * Recharts 標準 Tooltip の中身（#443）。
 *
 * 自前の index 比例オーバーレイ（旧 HoverTooltip）は、X 軸を実時間軸（number 軸）に
 * した #436 で位置が合わなくなり、さらに Recharts v3 では number 軸の
 * `activeTooltipIndex` が文字列/null で返るため index 判定自体が壊れていた
 * （ツールチップが一切出なくなっていた）。折れ線は X 軸にアイコンが無く日付ラベル
 * だけなので、標準 Tooltip に最寄り点判定と位置合わせを任せ、content で全系列の値を
 * まとめて表示する。
 */
function LineTooltipContent({ active, payload, series }: {
  active?:  boolean
  payload?: ReadonlyArray<{ payload?: LinePoint }>
  series:   LineSeries[]
}) {
  if (!active || !payload || payload.length === 0) return null
  const point = payload[0]?.payload
  if (!point) return null
  // 欠測バケット（行も値も無い）の上ではツールチップ本体を出さない。
  const row = point.row
  if (!row && series.every(s => point.values[s.id] === null)) return null
  const hasWinCountMetric = series.some(s => SCATTER_WIN_COUNT_METRICS.has(s.metric))
  const shown = series.filter(s =>
    !(hasWinCountMetric && SCATTER_WIN_COUNT_METRICS.has(s.metric)) &&
    // パワーは値のある線だけ出す（ブキが多いと長くなるため）
    !(s.connect && point.values[s.id] === null))
  const winCountLine = row && row.total > 0 ? winCountTooltipText(row.total, row.wins, row.draws) : null
  return (
    <div className="line-tooltip">
      <div className="hover-tt-title">{point.label}</div>
      {shown.map(s => (
        <div key={s.id} className="hover-tt-row" style={{ color: s.color }}>
          {s.label}: {formatMetric(point.values[s.id], s.metric)}
        </div>
      ))}
      {winCountLine && (
        <div className={`hover-tt-row${shown.length > 0 ? ' hover-tt-row--muted' : ''}`}>{winCountLine}</div>
      )}
    </div>
  )
}

/**
 * 複数系列の凡例（#463）。
 *
 * Recharts 標準 Legend だと左右どちらに載っているかが分からないので、系列を
 * 左軸／右軸に分け、それぞれ左寄せ・右寄せで並べる。1 系列だけのときは出さない。
 * padLeft / padRight はチャート本体の Y 軸幅＋余白に合わせ、凡例を描画域の枠内に収める。
 */
function LineAxisLegend({ series, axisOf, padLeft, padRight }: {
  series:   LineSeries[]
  axisOf:   (s: LineSeries) => 'left' | 'right'
  padLeft:  number
  padRight: number
}) {
  if (series.length <= 1) return null
  const item = (s: LineSeries) => (
    <span key={s.id} className="line-axis-legend-item" style={{ color: s.color }}>
      <span className="line-axis-legend-swatch" style={{ background: s.color }} />
      {s.label}
    </span>
  )
  return (
    <div
      className="line-axis-legend"
      style={{ paddingLeft: padLeft, paddingRight: padRight }}
    >
      <div className="line-axis-legend-side line-axis-legend-side--left">
        {series.filter(s => axisOf(s) === 'left').map(item)}
      </div>
      <div className="line-axis-legend-side line-axis-legend-side--right">
        {series.filter(s => axisOf(s) === 'right').map(item)}
      </div>
    </div>
  )
}

type PowerScale = {
  domain: [number, number]
  ticks:  number[]
  /** 横の補助線を引く値。目盛の間隔の 2 倍の倍数だけ（100 ごとの目盛なら 200 ごと）。 */
  grid:   number[]
}

/**
 * パワー（X パワー・ブキチャレパワー）の軸の範囲と目盛（#914）。
 * 間隔は 50 → 100 → 200 のうち、目盛が 8 本以下に収まる最小のもの。範囲は値を含む間隔の倍数で切る。
 * 横の補助線は目盛 1 本おき（間隔の 2 倍の倍数）。
 */
function powerScale(min: number, max: number): PowerScale {
  const step = [50, 100, 200, 500].find(s => (Math.ceil(max / s) - Math.floor(min / s)) <= 8) ?? 500
  const lo = Math.floor(min / step) * step
  let hi = Math.ceil(max / step) * step
  if (hi === lo) hi = lo + step
  const ticks: number[] = []
  for (let v = lo; v <= hi; v += step) ticks.push(v)
  return { domain: [lo, hi], ticks, grid: ticks.filter(v => v % (step * 2) === 0) }
}

/** Y 軸ラベル（軸グループ名）の共通スタイル。 */
const axisLabelStyle = {
  fill: 'var(--text)',
  fontSize: 10,
  fontWeight: 600,
} as const

/**
 * 時系列の線グラフ。X 軸は db_grouped_stats が返す時系列キー（日 / 3日 / 週 / 月）。
 *
 * - 複数メトリクス対応（#436）。軸グループごとに左右 2 軸へ自動割当。
 * - X 軸は実時間軸（timestamp の number 軸）。欠測バケットは null 埋めして線を切る
 *   （connectNulls={false}）。孤立バケット（両隣が欠測）は点のみ描かれる。
 * - X パワー・ブキチャレパワー（#914）は `power` から取る。値の無い期間をまたいで線をつなぐ。
 *   ブキチャレパワーはブキごとに 1 本ずつ線を引く。シーズンが変わるところでは線を切る（#935）。
 * - `each`（#935）のときは期間でまとめず、パワーの 1 点ずつを試合の日に置く（#937）。
 *   その日の試合は、日の幅いっぱいに時刻の順で等間隔に並べる。
 * - X 軸の範囲は、どれかの線に値がある最初のバケットから最後のバケットまで。
 *   `range`（期間がシーズンのとき・#937）があれば、値が無くてもその範囲で出す。
 * - 勝率グループの軸は固定 0–100% スケール、その他は相対スケール。
 * - 勝率以外の Y 軸目盛は整数（#639）。回/バトルが 1.5 のように割れるのを防ぐ。
 * - ツールチップは Recharts 標準 Tooltip（#443）。全系列の値を 1 つにまとめて表示。
 * - 二軸時は Y 軸に軸グループ名を出し、凡例を左右の軸側へ寄せる（#463）。
 */
export function LineChart({
  data, metrics, groupBy, power, each = false, range = null, height = 260,
}: {
  data:     GroupedStatsRow[]
  metrics:  MetricKey[]
  groupBy:  GroupByKey
  /** X パワー・ブキチャレパワー（#914）。そのメトリクスを選んでいないときは無くてよい。 */
  power?:   PowerSeries | null
  /** 1 戦ごとの推移（#935）。`power` は 1 戦ごとの点、メトリクスはパワーだけのときに使う。 */
  each?:    boolean
  /** 横軸の範囲（`YYYY-MM-DD`・両端を含む・#937）。期間がシーズンのときだけ。値が無くてもこの範囲で出す。 */
  range?:   { from: string; to: string } | null
  height?:  number
}) {
  const series = buildSeries(metrics, power)
  const powerKeys = metrics.some(isPowerMetric) && power
    ? [...power.x_power.map(p => p.key), ...power.weapon_power.map(p => p.key), ...(power.event_power ?? []).map(p => p.key)]
    : []
  const valuesOf = (row: GroupedStatsRow | null, key: string) =>
    Object.fromEntries(series.map(ls => [ls.id, ls.value(row, key)]))
  // 期間がシーズンのとき（#937）は、範囲の最初と最後の期間まで空の期間で埋める。
  const rangeKeys = range ? [bucketKeyContaining(range.from, groupBy), bucketKeyContaining(range.to, groupBy)] : []
  const allPoints: LinePoint[] = each
    // 1 戦ごと（#935）: 横軸は試合の日（#937）。
    ? spreadInDay([...new Set(powerKeys)].sort()
        .map(key => ({ key, values: valuesOf(null, key) }))
        .filter(p => series.some(s => p.values[s.id] !== null)))
        .map(p => ({ ...p, label: formatBattleTime(p.key), row: null }))
    : buildTimeSeries(data, groupBy, [...powerKeys, ...rangeKeys]).map((s: TimeSeriesSlot) => {
        const key = bucketKeyOf(new Date(s.t), groupBy)
        return {
          t:      s.t,
          key,
          label:  formatBucketLabel(s.t, groupBy),
          row:    s.row,
          values: valuesOf(s.row, key),
        }
      })
  // X 軸は、選んだ線のどれかに値がある最初から最後まで（#914）。パワーだけを選んだとき、
  // 試合はあっても値の無い期間（X マッチ・チャレンジをしていない期間）から始めない。
  // 期間がシーズンのとき（#937）は、値が無くてもシーズン初日から出すので切らない。
  const hasValue = (p: LinePoint) => series.some(s => p.values[s.id] !== null)
  const first = allPoints.findIndex(hasValue)
  const last  = allPoints.length - 1 - [...allPoints].reverse().findIndex(hasValue)
  const chartData = range || first < 0 ? allPoints : allPoints.slice(first, last + 1)

  // 1 戦ごとの横軸の範囲（#937）。シーズンならその範囲、それ以外は点のある最初の日から最後の日まで。
  // 点は日の幅いっぱいに並べるので、端の日も 1 日ぶんの幅を取る。
  const eachFrom = range?.from ?? chartData[0]?.key.slice(0, 10)
  const eachTo   = range?.to   ?? chartData[chartData.length - 1]?.key.slice(0, 10)
  const eachDomain: [number, number] | null = each && eachFrom && eachTo
    ? [dayStartMs(eachFrom), dayStartMs(eachTo) + DAY_MS - 1]
    : null

  // 軸の左右割当: 最初に選んだ系列のグループ = 左軸、2 つ目に現れた別グループ = 右軸。
  // それ以降の同グループ系列は同じ軸に同居する（UI 側で軸グループは 2 つまでに制限済み）。
  const axisOfMetric = new Map<MetricKey, 'left' | 'right'>()
  let leftGroup: AxisGroup | null = null
  let rightGroup: AxisGroup | null = null
  for (const m of metrics) {
    const g = axisGroupOf(m)
    if (leftGroup === null || leftGroup === g) { leftGroup = g; axisOfMetric.set(m, 'left') }
    else { rightGroup = g; axisOfMetric.set(m, 'right') }
  }
  const axisOf = (s: LineSeries) => axisOfMetric.get(s.metric) ?? 'left'
  const hasRightAxis = rightGroup !== null

  // パワーの軸は、目盛を 50 / 100 / 200 の切りのよい間隔にする（#914）。
  const powerScaleOf = (side: 'left' | 'right') => {
    const vals = chartData.flatMap(p =>
      series.filter(s => axisOf(s) === side).map(s => p.values[s.id]).filter((v): v is number => v !== null))
    return vals.length > 0 ? powerScale(Math.min(...vals), Math.max(...vals)) : null
  }
  const scaleOf = (side: 'left' | 'right', g: AxisGroup | null) => g === 'power' ? powerScaleOf(side) : null
  const leftScale  = scaleOf('left', leftGroup)
  const rightScale = scaleOf('right', rightGroup)

  const domainOf = (g: AxisGroup | null, scale: PowerScale | null): [number, number] | ['auto', 'auto'] =>
    scale ? scale.domain : g === 'win_rate' ? [0, 1] : ['auto', 'auto']
  const tickFormatterOf = (g: AxisGroup | null) =>
    g === 'win_rate'
      ? (v: number) => `${(v * 100).toFixed(0)}%`
      : (v: number) => String(Math.round(v))

  // 軸グループ名の縦書きラベルぶん、少し余白を取る。
  // margin.right は Recharts のプロット右端余白。凡例の左右パディングは
  // Y 軸幅＋この余白に合わせ、描画域（枠）の内側に揃える。
  const chartMarginRight = 8
  const leftPad  = 48
  const rightPad = hasRightAxis ? 48 : 8

  return (
    <div className="chart-hover-area">
    <ResponsiveContainer width="100%" height={height}>
      <RLineChart data={chartData} margin={{ top: 4, right: chartMarginRight, left: 0, bottom: 4 }}>
        {/* 横線は左軸の目盛に合わせる。Y 軸に id を付けているので、grid にも同じ id を渡さないと
            目盛が見つからず、上端の 1 本しか引かれない（Recharts v3 の既定は yAxisId=0）。
            左軸がパワーのときは、目盛 1 本おきにだけ引く。 */}
        <CartesianGrid yAxisId="left" strokeDasharray="3 3" stroke="var(--border)" vertical={false}
          horizontalValues={leftScale?.grid} />
        <XAxis
          dataKey="t"
          type="number"
          domain={eachDomain ?? ['dataMin', 'dataMax']}
          ticks={eachDomain ? dayTicks(eachDomain[0], eachDomain[1]) : undefined}
          tickFormatter={formatTickDate}
          height={28}
          tick={{ fill: 'var(--text)', fontSize: 10, fontWeight: 600 } as object}
        />
        <YAxis
          yAxisId="left"
          tick={{ fill: 'var(--text)', fontSize: 10, fontWeight: 600 } as object}
          width={leftPad}
          allowDecimals={leftGroup === 'win_rate'}
          tickFormatter={tickFormatterOf(leftGroup)}
          domain={domainOf(leftGroup, leftScale)}
          ticks={leftScale?.ticks}
          label={leftGroup ? {
            value: AXIS_GROUP_LABELS[leftGroup],
            angle: -90,
            position: 'insideLeft',
            offset: 8,
            style: axisLabelStyle,
          } : undefined}
        />
        {hasRightAxis && rightGroup && (
          <YAxis
            yAxisId="right"
            orientation="right"
            tick={{ fill: 'var(--text)', fontSize: 10, fontWeight: 600 } as object}
            width={rightPad}
            allowDecimals={rightGroup === 'win_rate'}
            tickFormatter={tickFormatterOf(rightGroup)}
            domain={domainOf(rightGroup, rightScale)}
            ticks={rightScale?.ticks}
            label={{
              value: AXIS_GROUP_LABELS[rightGroup],
              angle: 90,
              position: 'insideRight',
              offset: 8,
              style: axisLabelStyle,
            }}
          />
        )}
        <Tooltip
          cursor={{ stroke: 'var(--border)', strokeDasharray: '3 3' }}
          isAnimationActive={false}
          content={(props: any) =>
            <LineTooltipContent active={props.active} payload={props.payload} series={series} />}
        />
        {/* パワーの線はシーズンごとに分けて描く（#935）。シーズンの中だけ、値の無い期間をまたいでつなぐ。 */}
        {series.flatMap(s => seasonSegments(s, chartData).map(season => (
          <Line
            key={season === null ? s.id : `${s.id}@${season}`}
            yAxisId={axisOf(s)}
            type="linear"
            dataKey={(d: LinePoint) =>
              season === null || s.seasonOf?.get(d.key) === season ? d.values[s.id] : null}
            name={s.label}
            stroke={s.color}
            strokeWidth={2}
            dot={{ fill: s.color, r: 1.5 }}
            activeDot={{ r: 2.5 }}
            connectNulls={s.connect}
            isAnimationActive={false}
          />
        )))}
      </RLineChart>
    </ResponsiveContainer>
    <LineAxisLegend
      series={series}
      axisOf={axisOf}
      padLeft={leftPad}
      padRight={rightPad + chartMarginRight}
    />
    </div>
  )
}
