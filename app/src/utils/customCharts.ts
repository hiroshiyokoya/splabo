import type { CustomChart, ChartShape, YComposition, GroupByKey, MetricKey } from '../types'
import { call } from './backend'

// splabo v0.8 統合(#241): キーは `splabo:shellCustomCharts`。
// 読み出しは新キー優先・旧 `chartoon:customCharts` フォールバック、書き込みは常に新キー。
const STORAGE_KEY     = 'splabo:shellCustomCharts'
const STORAGE_KEY_OLD = 'chartoon:customCharts'

/**
 * 復元漏れを型で防ぐための補助型（#390）。
 *
 * `CustomChart` は optional フィールドが多く、`loadCustomCharts()` の明示列挙から
 * 抜けても型エラーにならない。実際 #381 で追加した `xLogScale` / `yLogScale` が
 * 取りこぼされ、リロードでログスケール設定が消えていた。
 *
 * `Required<>` でキーを必須化する（値は `undefined` 可のまま）ことで、
 * `CustomChart` にフィールドを足して復元処理へ書き忘れると tsc が落ちる。
 */
type RestoredChart = { [K in keyof Required<CustomChart>]: CustomChart[K] }

/** 旧形式（v1: shape/yComposition 分離前、`type` 1 本、title あり）→ 新形式へ変換する。
 *  title はもう持たないので捨てる。 */
interface CustomChartV1 {
  id:      string
  title?:  string
  type:    'simple_bar' | 'stacked_winrate' | 'attack_defense'
  groupBy: GroupByKey
  metric?: MetricKey
}

function migrateV1(old: CustomChartV1): CustomChart {
  const yComposition: YComposition =
    old.type === 'simple_bar'      ? 'single_metric'   :
    old.type === 'stacked_winrate' ? 'stacked_winrate' :
                                     'attack_defense'
  return {
    id:           old.id,
    shape:        'bar' as ChartShape,
    yComposition,
    groupBy:      old.groupBy,
    metric:       fixupAvgDuration(old.metric),
  }
}

/** #436: `avg_duration` メトリクスは削除されたので、保存済みグラフに残っていたら勝率へ退避する
 *  （#351 のヒートマップ SUM_METRICS 退避と同じパターン）。型からは既に外れているので
 *  ここでは未知の文字列として比較する。 */
function fixupAvgDuration<T extends string | undefined>(m: T): T {
  return (m === 'avg_duration' ? 'win_rate' : m) as T
}

/** localStorage から読み込み。新旧両形式を許容し、新形式に正規化して返す。
 *  旧形式の `title` フィールドは捨てる（タイトルは常に autoChartTitle で算出するため）。 */
export function loadCustomCharts(): CustomChart[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY) ?? localStorage.getItem(STORAGE_KEY_OLD)
    if (!raw) return []
    const parsed = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    const result: CustomChart[] = []
    for (const c of parsed) {
      if (typeof c !== 'object' || c === null) continue
      if (typeof c.id !== 'string' || typeof c.groupBy !== 'string') continue
      // 新形式：shape と yComposition が揃っているもの（title は無視）
      // CustomChart の全フィールドを明示的に復元する（#224）。
      // 型注釈で **全キーを必須化** しているので、CustomChart にフィールドを足して
      // ここへの追記を忘れると tsc が落ちる。optional フィールドは省略しても
      // 型エラーにならず #381 のログスケールが取りこぼされたため（#390）。
      if (typeof c.shape === 'string' && typeof c.yComposition === 'string') {
        // #436: metric の avg_duration は勝率へ退避。metrics は同様に退避したうえで重複を除く。
        const migratedMetrics: MetricKey[] | undefined = Array.isArray(c.metrics)
          ? Array.from(new Set((c.metrics as string[]).map(fixupAvgDuration))) as MetricKey[]
          : undefined
        const restored: RestoredChart = {
          id:              c.id,
          shape:           c.shape,
          yComposition:    c.yComposition,
          groupBy:         c.groupBy,
          metric:          fixupAvgDuration(c.metric),
          metrics:         migratedMetrics,
          groupBy2:        c.groupBy2,
          topN:            c.topN,
          powerEach:       c.powerEach === true ? true : undefined,
          xNumericMetric:  c.xNumericMetric,
          xBinWidth:       c.xBinWidth,
          yNumericMetric:  c.yNumericMetric,
          yBinWidth:       c.yBinWidth,
          dotUnit:         c.dotUnit,
          xMetric:         c.xMetric,
          yMetric:         c.yMetric,
          sizeMetric:      c.sizeMetric,
          colorMetric:     c.colorMetric,
          xLogScale:       c.xLogScale,
          yLogScale:       c.yLogScale,
          scatterPointStyle: c.scatterPointStyle,
          scatterImageSize:  c.scatterImageSize,
        }
        result.push(restored)
        continue
      }
      // 旧形式：type フィールドのみ → マイグレーション
      if (typeof c.type === 'string') {
        result.push(migrateV1(c as CustomChartV1))
        continue
      }
      // 不明形式はスキップ
    }
    return result
  } catch {
    return []
  }
}

/**
 * カスタムグラフの定義が外から変わったときに window へ流すイベント（#819）。
 * デスクトップではスマホからの保存（`custom_charts_changed`）を localStorage に写したあとに流し、
 * ダッシュボードが読み直す。
 */
export const CUSTOM_CHARTS_CHANGED_EVENT = 'splabo:customChartsChanged'

/** localStorage に保存。store（settings.json）へもミラーする（#241）。 */
export function saveCustomCharts(charts: CustomChart[]): void {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(charts))
  void import('./settingsStore').then(m => m.mirrorToStore())
}

/** スマホから PC へのグラフの操作（#820。PC 側は `custom_charts.rs`） */
export type RemoteChartOp =
  | { kind: 'save'; chart: CustomChart }
  | { kind: 'delete'; id: string }
  | { kind: 'reorder'; ids: string[] }

/**
 * スマホ Web 版: グラフの操作を PC に送って保存させる（#820）。
 * PC が返した新しい並びを、このブラウザの写し（localStorage）にも入れ、正規化して返す。
 */
export async function applyRemoteChartOp(op: RemoteChartOp): Promise<CustomChart[]> {
  const charts =
    op.kind === 'save'   ? await call<unknown[]>('custom_chart_save', { chart: op.chart }) :
    op.kind === 'delete' ? await call<unknown[]>('custom_chart_delete', { id: op.id }) :
                           await call<unknown[]>('custom_charts_reorder', { ids: op.ids })
  localStorage.setItem(STORAGE_KEY, JSON.stringify(charts))
  return loadCustomCharts()
}

/** ランダムな ID を生成。crypto.randomUUID が無い環境向けにフォールバックも用意。 */
export function generateChartId(): string {
  if (typeof crypto !== 'undefined' && 'randomUUID' in crypto) {
    return crypto.randomUUID()
  }
  return `chart-${Date.now()}-${Math.floor(Math.random() * 1_000_000)}`
}

/** 新規チャート作成用のデフォルト値。タイトルは持たず autoChartTitle で算出される。 */
export function newChartDefault(): CustomChart {
  return {
    id:           generateChartId(),
    shape:        'bar',
    yComposition: 'single_metric',
    groupBy:      'weapon',
    metric:       'win_rate',
  }
}

/** カスタムグラフを全削除して localStorage からも消す（ダッシュボードをリセット）。 */
export function clearCustomCharts(): void {
  localStorage.removeItem(STORAGE_KEY)
  localStorage.removeItem(STORAGE_KEY_OLD)
  void import('./settingsStore').then(m => m.mirrorToStore())
}
