<script setup lang="ts">
import { shallowRef } from 'vue'
import { guard } from '@/lib/guard'
import DeviceStream from './DeviceStream.vue'
import ModalDialog from './ModalDialog.vue'

/** The device and the stream of a viewer now. Each look is in the audit trail. */
const { first, again } = defineProps<{ first: any; again: () => Promise<any> }>()
const emit = defineEmits<{ close: [] }>()
const d = shallowRef(first)
const refresh = guard(async () => { d.value = await again() })
</script>

<template>
  <ModalDialog v-slot="{ close }" class="max-w-4xl" @close="emit('close')">
    <h2>{{ d.device_name }} of {{ d.user }}</h2>
    <DeviceStream :about="d" :stream="d.stream" />
    <p class="muted small mt-2">The app sends these values, because the person there allowed it. The box checks them. Devices on the Clients page has the last connections.</p>
    <div class="row mt-4 justify-end"><button id="vd-refresh" class="btn" type="button" @click="refresh">Refresh</button><button class="btn" type="button" @click="close">Close</button></div>
  </ModalDialog>
</template>
