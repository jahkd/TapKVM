import { computed, reactive, shallowRef } from 'vue'
import { api } from './api'
import { can } from './session'
import { joinDirPath, recFolderLine, splitDirPath } from './pure.js'

/** Recordings and backups go to a storage location (this device, a share, a USB drive) and a sub-folder in it (D97). */
export const locations = shallowRef<any[]>([])
export async function loadLocations() {
  if (!can('settings.view|recording.manage')) throw new Error('Your account may not see this.')
  locations.value = (await api('/api/storage/locations')).locations
}

export function useFolder(sub: string, { ram = false } = {}) {
  const f = reactive({ loc: '', sub })
  const options = computed(() => locations.value.filter((l) => ram || l.kind !== 'ram').map((l) => ({
    path: l.path as string, off: !l.available,
    text: `${l.label}${l.available ? (l.free_bytes == null ? '' : ` · ${(l.free_bytes / 1e9).toFixed(1)} GB free`) : ' (not connected)'}`,
  })))
  /** Shows a saved folder. */
  const set = (dir: string) => {
    const p = splitDirPath(locations.value, dir)
    if (p) Object.assign(f, p)
    else if (!options.value.some((o) => o.path === f.loc)) f.loc = options.value.find((o) => !o.off)?.path ?? ''
  }
  return { f, options, set, dir: () => joinDirPath(f.loc, f.sub), line: computed(() => recFolderLine(locations.value, f.loc, f.sub)), place: computed(() => locations.value.find((l) => l.path === f.loc)) }
}
