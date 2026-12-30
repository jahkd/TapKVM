<script setup lang="ts">
import { computed } from 'vue'
import { ntpServerLine } from '@/lib/pure.js'
import ModalDialog from './ModalDialog.vue'

const { result } = defineProps<{ result: any }>()
const emit = defineEmits<{ close: [] }>()
const secs = (ms: number) => (ms / 1000).toFixed(1)
const text = computed(() => {
  const h = result.https ?? {}
  if (!h.result) return h.skipped ?? ''
  if (h.result.delta_ms != null) return `corrected by ${secs(h.result.delta_ms)} s`
  return h.result.unchanged ? 'HTTPS time agrees (no change)' : h.result.error
})
</script>

<template>
  <ModalDialog v-slot="{ close }" @close="emit('close')">
    <h2>Time sync</h2>
    <p>{{ text }}</p>
    <p v-for="x in result.https?.sources" :key="x.source" class="small"><span class="chip" :class="x.error ? 'err' : 'ok'">{{ x.source }}</span> {{ x.error || `${secs(x.offset_ms)} s` }}</p>
    <p class="small muted mt-2">NTP servers: {{ ntpServerLine(result.ntp) }}{{ result.ntp?.note ? ` (${result.ntp.note})` : '' }}</p>
    <div class="row mt-4 justify-end"><button class="btn" type="button" @click="close">Close</button></div>
  </ModalDialog>
</template>
