<script setup lang="ts">
import { computed } from 'vue'
import { post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { guard } from '@/lib/guard'
import { restartNote } from '@/lib/pure.js'
import { can } from '@/lib/session'
import { refreshStatus, status } from '@/lib/status'

const note = computed(() => restartNote(status.value?.restart_notice))
const mayPostpone = computed(() => can('kvm.control|system.manage'))
const postpone = guard(async (until: 'hour' | 'window') => {
  const r = await post('/api/jobs/system_updates/postpone', { until })
  toast(`Restart postponed to ${new Date(r.after * 1000).toLocaleString()}`)
  await refreshStatus()
})
</script>

<template>
  <div v-if="note" id="restart-note" class="banner warn m-3">
    <p><span role="alert">{{ note.text }}</span> Time left: <b class="tabular-nums">{{ note.left }}</b></p>
    <div v-if="mayPostpone" class="row mt-2">
      <button v-if="note.hour" id="rn-hour" class="btn btn-sm" type="button" @click="postpone('hour')">Postpone one hour</button>
      <button id="rn-window" class="btn btn-sm" type="button" @click="postpone('window')">Postpone to the next window</button>
    </div>
  </div>
</template>
