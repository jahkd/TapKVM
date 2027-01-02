<script setup lang="ts">
import { computed, onScopeDispose, shallowRef } from 'vue'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import { download, ensureElevated } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { ask } from '@/lib/ask-fields'
import { confirmDialog, toast } from '@/lib/dialogs'
import { upload, viewFile } from '@/lib/files'
import { fmtTime } from '@/lib/format'
import { guard, isQuiet } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { useServerPages } from '@/lib/paging'
import { fmtBytes, folderNameProblem, uploadPlan, viewerKind } from '@/lib/pure.js'
import { can } from '@/lib/session'

const path = shallowRef('/')
// eslint-disable-next-line @typescript-eslint/no-use-before-define -- the list and its pages need each other
const dir = useLoad(() => api(`/api/files/list?path=${encodeURIComponent(path.value)}&${pages.query}`), { perm: 'files.read', now: false })
const here = computed<string>(() => dir.data.value?.path ?? '/')
const entries = computed<any[]>(() => dir.data.value?.entries ?? [])
const pages = useServerPages(() => dir.data.value, () => dir.load(), { size: 100, rows: () => entries.value.length })
void dir.load()
const crumbs = computed(() => {
  const parts = here.value.split('/').filter(Boolean)
  return parts.map((name, i) => ({ name, path: `/${parts.slice(0, i + 1).join('/')}` }))
})
const write = computed(() => can('files.write'))
const full = (name: string) => `${here.value === '/' ? '' : here.value}/${name}`
/** The newest click wins, whichever answer comes last (useLoad). */
const open = (to: string) => { path.value = to; pages.first(); return dir.load() }
const reload = () => { path.value = here.value; return dir.load() }
const up = () => open(here.value.replace(/\/[^/]+\/?$/, '') || '/')
const rowClick = (ev: MouseEvent, e: any) => { if (e.kind === 'dir' && !(ev.target as Element).closest('button, a')) void open(full(e.name)) }

const newFolder = guard(async () => {
  const v = await ask({
    title: 'New folder in', code: here.value, action: 'Create', fields: [{ name: 'folder_name', label: 'Folder name', required: true }],
    check: (x) => { const message = folderNameProblem(x.folder_name); return message ? { name: 'folder_name', message } : null },
  })
  await post('/api/files/mkdir', { path: here.value, name: v.folder_name.trim() })
  await reload()
})
const get = guard(async (p: string) => { await ensureElevated(); download(`/api/files/download?path=${encodeURIComponent(p)}`) })
const view = guard(async (e: any) => {
  await ensureElevated()
  await viewFile({ title: full(e.name), url: `/api/files/view?path=${encodeURIComponent(full(e.name))}`, name: e.name, size: Number(e.size) })
})
const rename = guard(async (from: string) => {
  const v = await ask({ title: 'Rename / move', action: 'Rename', fields: [{ name: 'new_path', label: 'New path', value: from, required: true, mono: true }] })
  await post('/api/files/rename', { from, to: v.new_path.trim() })
  await reload()
})
const remove = guard(async (p: string, folder: boolean) => {
  const v = await ask({ title: 'Delete', code: p, text: 'This cannot be undone.', action: 'Delete', fields: folder ? [{ name: 'recursive', label: 'Delete the folder and everything in it', kind: 'check' }] : [] })
  await post('/api/files/delete', { path: p, recursive: !!v.recursive })
  await reload()
})

const progress = shallowRef<number | null>(null)
let gone = false
onScopeDispose(() => { gone = true })
const replace = (dest: string) => confirmDialog(`${dest} exists. Overwrite?`, { title: 'File already exists', action: 'Overwrite', danger: true })
async function sendFile(f: File, dest: string, exists: boolean): Promise<boolean> {
  const send = async (overwrite: boolean) => {
    await ensureElevated() // before the bytes go out: an upload cannot ask for the code
    progress.value = 0
    await upload(`/api/files/upload?path=${encodeURIComponent(dest)}&overwrite=${overwrite}`, f, (p) => { progress.value = p })
  }
  // Asked before sending, so the file goes over the network one time.
  if (exists && !(await replace(dest))) return false
  try { await send(exists) } catch (e) {
    // A file of that name appeared after the list: ask, and send again.
    if (exists || !/already exists/.test((e as Error).message)) throw e
    if (!(await replace(dest))) return false
    await send(true)
  }
  return true
}
/** Each file on its own: one that fails is shown, and the next one goes on. */
const uploadFiles = guard(async (ev: Event) => {
  const input = ev.target as HTMLInputElement
  const files = [...(input.files ?? [])]
  progress.value = 0
  try {
    const plan = uploadPlan(entries.value, files, here.value)
    for (const [i, f] of files.entries()) {
      const { dest, exists, dir: folder } = plan[i]!
      try {
        if (folder) throw new Error(`${dest} is a folder`)
        if (await sendFile(f, dest, exists)) toast(`Uploaded ${f.name}`)
      } catch (e) {
        if (isQuiet(e)) throw e
        toast(`${f.name}: ${(e as Error).message}`, true)
      }
    }
  } finally {
    input.value = ''
    progress.value = null
    if (!gone) void reload()
  }
})
</script>

<template>
  <div class="card">
    <div class="row">
      <nav id="fm-crumbs" class="crumbs flex-1" aria-label="Folder">
        <button type="button" class="link" @click="open('/')">/</button>
        <template v-for="(c, i) in crumbs" :key="c.path"><span v-if="i" class="muted">/</span><button type="button" class="link" @click="open(c.path)">{{ c.name }}</button></template>
      </nav>
      <button id="fm-up" class="btn btn-sm" type="button" @click="up">Up</button>
      <button id="fm-refresh" class="btn btn-sm" type="button" @click="reload">Refresh</button>
      <template v-if="write">
        <button id="fm-mkdir" class="btn btn-sm" type="button" @click="newFolder">New folder…</button>
        <label id="fm-upload-btn" class="btn btn-sm relative focus-within:outline-2 focus-within:outline-offset-2 focus-within:outline-brand-500 has-disabled:opacity-50">Upload…<input id="fm-upload" type="file" class="sr-only" multiple :disabled="progress !== null" @change="uploadFiles"></label>
      </template>
      <progress v-if="progress !== null" id="fm-progress" max="100" :value="progress" aria-label="Upload progress" />
    </div>
    <p class="muted small my-2">Whole filesystem, as root. Downloads and changes need elevation and are audited. Folders download as .tar.gz. View shows text, images, PDF and recordings.</p>
    <DataTable id="fm-table" fold="wide" :heads="['Name', 'Size', 'Modified', 'Mode', 'Owner', '']" :count="entries.length" :state="dir.state.value" :error="dir.error.value" empty="This folder is empty.">
      <tr v-for="e in entries" :key="e.name" :class="{ clickable: e.kind === 'dir' }" @click="rowClick($event, e)">
        <td class="font-mono"><template v-if="e.kind === 'dir'">📁 <button type="button" class="link" @click="open(full(e.name))">{{ e.name }}</button></template><template v-else>{{ e.name }}</template><span v-if="e.link" class="muted"> → {{ e.link }}</span></td>
        <td>{{ e.kind === 'file' ? fmtBytes(e.size) : '' }}</td><td>{{ fmtTime(e.mtime) }}</td><td class="font-mono small">{{ e.mode }}</td><td>{{ e.owner }}</td>
        <td class="actions">
          <button v-if="e.kind === 'file' && viewerKind(e.name, e.size).kind !== 'none'" class="btn btn-sm" type="button" @click="view(e)">View</button>
          <button class="btn btn-sm" type="button" @click="get(full(e.name))">Download</button>
          <template v-if="write"><button class="btn btn-sm" type="button" @click="rename(full(e.name))">Rename</button><button class="btn btn-sm btn-danger" type="button" @click="remove(full(e.name), e.kind === 'dir')">Delete</button></template>
        </td>
      </tr>
    </DataTable>
    <PageBar id="fm-pages" :p="pages" />
  </div>
</template>
