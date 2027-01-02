<script setup lang="ts">
import { computed, onMounted, onUnmounted } from 'vue'
import { api, post } from '@/lib/api'
import { guard } from '@/lib/guard'
import { bellOpen, loadNotices, notices, scheduleNotices } from '@/lib/notices'
import { fromOldLink } from '@/lib/pages'
import { usePaging } from '@/lib/paging'
import { noticeView } from '@/lib/pure.js'
import { clock } from '@/lib/status'
import ModalDialog from './ModalDialog.vue'
import PageBar from './PageBar.vue'

const emit = defineEmits<{ close: [] }>()
const TONE: Record<string, string> = { good: 'ok', bad: 'err', warn: 'warn' }
const pages = usePaging(() => notices.value, { size: 25 })
const rows = computed(() => pages.rows.map((n) => ({
  n, v: noticeView(n, clock.value), to: n.link ? (fromOldLink('/', n.link) ?? n.link) : '',
})))

const dismiss = guard(async (ids: number[]) => {
  if (ids.length) await post('/api/notices/dismiss', { ids })
  await loadNotices()
})
const readAll = guard(async () => { await post('/api/notices/read', { all: true }); await loadNotices() })
const clearFinished = () => dismiss(notices.value.filter((n) => n.state !== 'running').map((n) => n.id))

onMounted(guard(async () => {
  bellOpen.value = true
  scheduleNotices()
  const ids = notices.value.filter((n) => !n.read).map((n) => n.id)
  if (ids.length) await api('/api/notices/read', { body: { ids } })
}))
onUnmounted(() => { bellOpen.value = false; void loadNotices() })
</script>

<template>
  <ModalDialog v-slot="{ close }" class="view-dlg" aria-labelledby="bell-title" @close="emit('close')">
    <div class="row mb-2">
      <h2 id="bell-title" class="!m-0">Tasks and alerts</h2><span class="flex-1" />
      <button id="bell-read-all" class="btn btn-sm" type="button" @click="readAll">Mark all read</button>
      <button id="bell-clear" class="btn btn-sm" type="button" @click="clearFinished">Clear finished</button>
      <button class="btn btn-sm" type="button" @click="close">Close</button>
    </div>
    <p class="muted small">Long actions you or others with the same permissions started, and warnings for what you look after. Kept for 30 days.</p>
    <div class="view-body">
      <p v-if="!rows.length" class="muted">Nothing here.</p>
      <div v-for="{ n, v, to } in rows" :key="n.id" class="card mt-2">
        <div class="row"><b class="flex-1"><span v-if="!n.read" class="chip warn">New</span> {{ n.title }}</b><span class="chip" :class="TONE[v.tone]">{{ v.state }}</span></div>
        <div v-if="v.detail" class="small mt-1">{{ v.detail }}</div>
        <progress v-if="v.progress !== null" class="mt-1 w-full" max="100" :value="v.progress" />
        <progress v-else-if="n.state === 'running'" class="mt-1 w-full" />
        <div class="row mt-1">
          <span class="muted small flex-1">{{ v.meta }}</span>
          <RouterLink v-if="to" class="small" :to="to" @click="close">Open</RouterLink>
          <button class="btn btn-sm" type="button" @click="dismiss([n.id])">Dismiss</button>
        </div>
      </div>
    </div>
    <PageBar id="bell-pages" :p="pages" back="Newer" forward="Older" />
  </ModalDialog>
</template>
