export function needrestartChip(v: any): [string, string] {
  if (!v) return ['not checked yet', '']
  const n = (v.services ?? []).length
  if (n) return [`${n} to restart`, 'warn']
  return v.kernel?.reboot || v.microcode_reboot ? ['restart the device', 'warn'] : ['all current', 'ok']
}
