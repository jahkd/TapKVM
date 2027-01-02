<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from 'vue'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import HintText from '@/components/HintText.vue'
import { ensureElevated } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { upload } from '@/lib/files'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { fmtBytes } from '@/lib/pure.js'

const media = useLoad(() => api('/api/kvm/media'), { perm: 'kvm.media' })
const r = media.data
const inserted = computed(() => r.value?.inserted)
const images = computed<any[]>(() => r.value?.images ?? [])
const pages = usePaging(() => images.value)
const insert = guard(async (name: string, mode: 'cdrom' | 'disk', writable = false) => {
  if (writable && !(await confirmDialog(`Insert "${name}" writable? The source will be able to change this image file.`, { title: 'Insert writable', action: 'Insert writable', danger: true }))) return
  await post('/api/kvm/media/insert', { name, mode, read_only: !writable })
  toast('Inserted')
  await media.load()
})
const remove = guard(async (name: string) => {
  if (!(await confirmDialog(`Delete the image "${name}"?`, { title: 'Delete image', action: 'Delete', danger: true }))) return
  await api(`/api/kvm/media/images/${encodeURIComponent(name)}`, { method: 'DELETE' })
  toast('Image deleted')
  await media.load()
})
const eject = guard(async () => { await post('/api/kvm/media/eject', {}); toast('Ejected'); await media.load() })

const picker = useTemplateRef<HTMLInputElement>('picker')
const progress = shallowRef<number | null>(null)
const send = guard(async () => {
  const f = picker.value?.files?.[0]
  if (!f) throw new Error('Choose an .iso or .img file first')
  if (!/\.(iso|img)$/i.test(f.name)) throw new Error('Only .iso and .img files')
  await ensureElevated() // the question comes before the bytes go out
  const go = (overwrite: boolean) => upload(`/api/kvm/media/upload?name=${encodeURIComponent(f.name)}${overwrite ? '&overwrite=true' : ''}`, f, (p) => { progress.value = p })
  progress.value = 0
  try {
    try { await go(false) } catch (e) {
      if (!/already there/.test((e as Error).message) || !(await confirmDialog(`${f.name} is already in the library. Replace it?`, { title: 'Image already there', action: 'Replace', danger: true }))) throw e
      await go(true)
    }
    toast(`Uploaded ${f.name}`)
    if (picker.value) picker.value.value = ''
  } finally {
    progress.value = null
    void media.load()
  }
})
</script>

<template>
  <div v-if="media.state.value !== 'denied'" id="media-card" class="card wide" data-section="media">
    <div class="row"><h2 class="!m-0">Virtual media</h2><span class="flex-1" /><span v-if="r" id="media-status" class="chip" :class="r.available ? 'ok' : r.enabled ? 'err' : ''">{{ r.available ? 'ready' : r.note || 'not available' }}</span></div>
    <HintText>Shows a disk image or an ISO file to the HDMI source as a USB drive or CD-ROM, to boot, install or update it.<template #more>Needs this board's own USB device port and <b>Remote control</b> turned on with <i>Virtual media</i> ticked. A CD-ROM is always read-only. A disk is read-only unless you choose <i>writable</i>, and then the source changes the image file.</template></HintText>
    <div class="row mt-2"><span id="media-inserted" class="small"><template v-if="inserted">In the drive: <b>{{ inserted.name }}</b> ({{ inserted.cdrom ? 'CD-ROM' : 'disk' }}, {{ inserted.read_only ? 'read-only' : 'writable' }})</template><template v-else-if="r">The drive is empty.</template></span><span class="flex-1" /><button id="media-eject" class="btn btn-sm" type="button" :disabled="!inserted" @click="eject">Eject</button></div>
    <DataTable id="media-images" class="mt-2" fold="mid" :heads="['Image', 'Size', '']" :count="images.length" :state="media.state.value" :error="media.error.value" empty="No images yet. Upload an .iso or .img file below.">
      <tr v-for="m in pages.rows" :key="m.name"><td>{{ m.name }} <span v-if="inserted?.name === m.name" class="chip ok">in the drive</span></td><td>{{ fmtBytes(m.size) }}</td><td class="row"><button class="btn btn-sm" type="button" :disabled="!r.available || m.size >= r.cdrom_max_bytes" @click="insert(m.name, 'cdrom')">Insert as CD-ROM</button><button class="btn btn-sm" type="button" :disabled="!r.available" @click="insert(m.name, 'disk')">Insert as disk</button><button class="btn btn-sm" type="button" :disabled="!r.available" :aria-label="`Insert ${m.name} as a writable disk`" @click="insert(m.name, 'disk', true)">…writable</button><button class="btn btn-sm" type="button" :disabled="inserted?.name === m.name" @click="remove(m.name)">Delete</button></td></tr>
    </DataTable>
    <PageBar id="media-pages" :p="pages" />
    <div class="row mt-3"><input id="media-file" ref="picker" type="file" accept=".iso,.img" class="field flex-1 min-w-0" aria-label="Disk image (.iso or .img)"><button id="media-upload" class="btn btn-sm" type="button" :disabled="progress !== null" @click="send">Upload image</button></div>
    <p v-if="r" id="media-space" class="muted small mt-1">Images are kept in {{ r.dir }}. Free space: {{ r.free_bytes == null ? 'unknown' : fmtBytes(r.free_bytes) }}. ISO files over {{ fmtBytes(r.cdrom_max_bytes) }} must be inserted as a disk.</p>
    <progress v-if="progress !== null" id="media-progress" class="w-full" max="100" :value="progress" aria-label="Upload" />
  </div>
</template>
