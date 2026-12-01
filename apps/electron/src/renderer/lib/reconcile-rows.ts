/** IPC 快照是 JSON 数据；重新读取同一记录会创建新对象，不能仅比较引用。 */
function sameSnapshot(a: unknown, b: unknown): boolean {
  if (a === b) return true
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object' || Array.isArray(a) !== Array.isArray(b)) return false
  const left = a as Record<string, unknown>
  const right = b as Record<string, unknown>
  const keys = Object.keys(left)
  return keys.length === Object.keys(right).length && keys.every(key => Object.hasOwn(right, key) && sameSnapshot(left[key], right[key]))
}

/** 快照读取期间被删除或更改的行优先；其余行接受宿主最新状态。 */
export function reconcileRows<T extends { id: string }>(
  before: T[], current: T[], incoming: T[],
  keepLocalChange?: (current: T, before?: T, incoming?: T) => T,
): T[] {
  if (current === before) return incoming
  const original = new Map(before.map(row => [row.id, row]))
  const latest = new Map(incoming.map(row => [row.id, row]))
  const existing = new Set(current.map(row => row.id))
  const preserved = current.map(row => sameSnapshot(row, original.get(row.id))
    ? latest.get(row.id) ?? row
    : keepLocalChange?.(row, original.get(row.id), latest.get(row.id)) ?? row)
  return [...preserved, ...incoming.filter(row => !existing.has(row.id) && !original.has(row.id))]
}
