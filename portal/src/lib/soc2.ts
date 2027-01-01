/** The security checks by SOC 2 criterion, for the overview. The evidence of each criterion is in docs/SOC2-EVIDENCE.md. */
export type Status = 'pass' | 'warn' | 'fail' | 'unknown'
export interface Check { id?: string; title: string; status: string; criteria: string; detail?: string; advice?: string; link?: string }
export interface Criterion { code: string; name: string; counts: Record<Status, number>; total: number; open: Check[] }

const NAMES: Record<string, string> = {
  'CC6.1': 'Sign-in, sessions and stored secrets',
  'CC6.2': 'New accounts',
  'CC6.3': 'Roles and least privilege',
  'CC6.6': 'Protection from the network',
  'CC6.7': 'Encryption of data in transit',
  'CC6.8': 'Protection from unwanted software',
  'CC7.1': 'Configuration and vulnerabilities',
  'CC7.2': 'Monitoring and audit trail',
  'CC7.3': 'Evaluation of security events',
  'CC8.1': 'Changes and updates',
  'A1.1': 'Capacity',
  'A1.2': 'Backup and recovery',
  'A1.3': 'Tests of the recovery',
}
const ORDER: Record<Status, number> = { fail: 0, warn: 1, unknown: 2, pass: 3 }
export const statusOf = (c: Check): Status => (Object.hasOwn(ORDER, c.status) ? c.status as Status : 'unknown')
export const countOf = (checks: Check[]) => checks.reduce((n, c) => { n[statusOf(c)]++; return n }, { pass: 0, warn: 0, fail: 0, unknown: 0 } as Record<Status, number>)
/** The checks that are not OK, the worst first. */
export const openOf = (checks: Check[]) => checks.filter((c) => statusOf(c) !== 'pass').sort((a, b) => ORDER[statusOf(a)] - ORDER[statusOf(b)])

/** A check with two criteria counts for both. The common criteria (CC) come first. */
export function byCriterion(checks: Check[]): Criterion[] {
  const found = new Map<string, Check[]>()
  for (const c of checks) for (const code of c.criteria.split(',').map((x) => x.trim()).filter(Boolean)) found.set(code, [...(found.get(code) ?? []), c])
  const key = (code: string) => `${code.startsWith('CC') ? 0 : 1}${code}`
  return [...found].sort(([a], [b]) => key(a).localeCompare(key(b), 'en', { numeric: true }))
    .map(([code, list]) => ({ code, name: NAMES[code] ?? '', counts: countOf(list), total: list.length, open: openOf(list) }))
}
