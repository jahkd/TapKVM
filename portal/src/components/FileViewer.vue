<script setup lang="ts">
import { onMounted, shallowRef } from 'vue'
import { guard } from '@/lib/guard'
import { fmtBytes, nextTextRange, viewerKind } from '@/lib/pure.js'
import ModalDialog from './ModalDialog.vue'

const { title, url, name, size } = defineProps<{ title: string; url: string; name: string; size: number }>()
const emit = defineEmits<{ close: [] }>()
const { kind, tooBig } = viewerKind(name, size)
const text = shallowRef('')
const more = shallowRef(false)
const note = shallowRef(tooBig ? `Too large to show here (${fmtBytes(size)}): download it instead.`
  : kind === 'pdf' ? 'Some browsers, such as Chrome and Edge, do not show a PDF here. Download it instead.' : '')
let offset = 0
const next = guard(async () => {
  const part = nextTextRange(offset, size)
  if (!part) return
  const r = await fetch(url, { headers: { Range: `bytes=${part.start}-${part.end}` }, credentials: 'same-origin' })
  if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || `could not read the file (${r.status})`)
  text.value += await r.text()
  offset = part.end + 1
  more.value = part.more
  note.value = part.more ? `Showing the first ${fmtBytes(offset)} of ${fmtBytes(size)}.` : ''
})
onMounted(() => { if (kind === 'text' && !tooBig) void next() })
</script>

<template>
  <ModalDialog v-slot="{ close }" class="view-dlg" aria-labelledby="view-title" @close="emit('close')">
    <div class="row mb-2"><h2 id="view-title" class="!m-0 min-w-0 flex-1 break-all">{{ title }}</h2><button class="btn btn-sm" type="button" @click="close">Close</button></div>
    <p v-if="note" class="muted small">{{ note }}</p>
    <div class="view-body">
      <template v-if="!tooBig">
        <pre v-if="kind === 'text'">{{ text }}</pre>
        <img v-else-if="kind === 'image'" :src="url" :alt="name">
        <iframe v-else-if="kind === 'pdf'" sandbox="" :title="name" :src="url" />
      </template>
      <video v-if="kind === 'video'" controls preload="metadata" :src="url" />
    </div>
    <button v-if="more" class="btn btn-sm mt-2" type="button" @click="next">Show more</button>
  </ModalDialog>
</template>
