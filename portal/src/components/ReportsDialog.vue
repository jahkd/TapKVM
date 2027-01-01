<script setup lang="ts">
import { fmtMs } from '@/lib/format'
import { connectionLength } from '@/lib/pure.js'
import DeviceStream from './DeviceStream.vue'
import ModalDialog from './ModalDialog.vue'

/** The last connections of a device (D263). Each look is in the audit trail. */
const { data } = defineProps<{ data: any }>()
const emit = defineEmits<{ close: [] }>()
const faults = (c: any) => (c.findings ?? []).filter((f: any) => f.level !== 'ok').length
</script>

<template>
  <ModalDialog v-slot="{ close }" class="max-w-4xl" @close="emit('close')">
    <h2>{{ data.device_name }} of {{ data.user }}</h2>
    <p v-if="!data.connections.length" class="muted mt-2">No reports. The person can have turned off Share diagnostics.</p>
    <details v-for="(c, i) in data.connections" :key="c.started" class="connection mt-2" :open="i === 0">
      <summary>{{ fmtMs(c.started) }}, {{ connectionLength(c.ended - c.started) }} <span class="chip" :class="faults(c) ? 'warn' : c.reports ? 'ok' : ''">{{ faults(c) ? 'Check' : c.reports ? 'OK' : 'No report' }}</span></summary>
      <DeviceStream :about="c.about" :stream="c" />
    </details>
    <p class="muted small mt-4">The app sends these values, because the person there allowed it. The box keeps the last {{ data.keep_connections }} connections for {{ data.keep_days }} days.</p>
    <div class="row mt-4 justify-end"><button class="btn" type="button" @click="close">Close</button></div>
  </ModalDialog>
</template>
