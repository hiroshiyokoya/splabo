/**
 * 棒グラフ用の「指標で全件ソート → 上位 N 件」（#509）。
 *
 * 以前は「バトル数上位 N → その中で並べ替え」だったため、
 * 勝率順などにすると試合数が中位の行が落ちていた。
 */
export const CHART_BAR_TOP_N = 14

/** 勝率ソート時に候補へ入れる最低バトル数。 */
export const WIN_RATE_MIN_BATTLES = 5

/**
 * ブキタブ・ステージタブを勝率で並べるときの段（#940）。
 * 0 = {@link WIN_RATE_MIN_BATTLES} 戦以上、1 = それ未満、2 = 未使用。
 * 表は全部の行を見せるので外さずに、この順で下に回す。並びを逆にしても段の順は変えない。
 */
export function winRateTier(total: number): 0 | 1 | 2 {
  if (total >= WIN_RATE_MIN_BATTLES) return 0
  return total > 0 ? 1 : 2
}

/**
 * 勝率順の対象外として薄く出す行か（#940, #942）。{@link WIN_RATE_MIN_BATTLES} 戦未満と未使用のどちらも。
 * 未使用だけ普通の濃さだと、5 戦未満の薄い行の下でかえって目立つ。
 */
export function isOutOfWinRateRank(total: number): boolean {
  return winRateTier(total) !== 0
}

export type ChartSortDir = 'desc' | 'asc'

/**
 * 選んだ指標で並べてから上位を返す。
 *
 * - 勝率ソート時は `getTotal(row) < minBattlesForWinRate` を除外
 * - 値が null の行は降順では末尾、昇順では先頭側（Infinity 扱い）
 */
export function rankRowsForBarChart<T>(
  rows: readonly T[],
  {
    getSortValue,
    getTotal,
    sortByWinRate,
    topN = CHART_BAR_TOP_N,
    dir = 'desc',
    minBattlesForWinRate = WIN_RATE_MIN_BATTLES,
  }: {
    getSortValue: (row: T) => number | null
    getTotal: (row: T) => number
    sortByWinRate: boolean
    topN?: number
    dir?: ChartSortDir
    minBattlesForWinRate?: number
  },
): T[] {
  const ascending = dir === 'asc'
  let pool = rows.slice()
  if (sortByWinRate) {
    pool = pool.filter(r => getTotal(r) >= minBattlesForWinRate)
  }
  pool.sort((a, b) => {
    const av = getSortValue(a)
    const bv = getSortValue(b)
    const aKey = av ?? (ascending ? Number.POSITIVE_INFINITY : Number.NEGATIVE_INFINITY)
    const bKey = bv ?? (ascending ? Number.POSITIVE_INFINITY : Number.NEGATIVE_INFINITY)
    return ascending ? aKey - bKey : bKey - aKey
  })
  return pool.slice(0, topN)
}
