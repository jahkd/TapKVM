<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue'
import PageForm from '@/components/PageForm.vue'
import { post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { guard } from '@/lib/guard'
import { can } from '@/lib/session'
import type { useWifi } from '@/lib/wifi'

const { wifi } = defineProps<{ wifi: ReturnType<typeof useWifi> }>()
const manage = can('network.manage')
const w = computed(() => wifi.data.value)
const choice = shallowRef('on')
const field = shallowRef(false)
// A load does not change the choice while a person uses the field.
watch(w, (v) => { if (v?.wifi_choice && !field.value) choice.value = v.wifi_choice }, { immediate: true })
const bt = computed(() => w.value?.bluetooth)
async function save() {
  const off = choice.value === 'off'
  if (choice.value !== 'on' && !(await confirmDialog(off
    ? 'Turn Wi-Fi off? Without the network cable, nobody can then reach this device: the setup hotspot does not start either.'
    : 'Use Wi-Fi only for the setup hotspot? The device then uses only the network cable. Without a network for 2 minutes, the hotspot starts.', { title: 'Wi-Fi', action: off ? 'Turn off' : 'Save', danger: off }))) return
  await post('/api/network/radio', { wifi: choice.value })
  toast('Wi-Fi setting saved')
  await wifi.load()
}
const toggleBluetooth = guard(async () => {
  const on = !bt.value
  await post('/api/network/radio', { bluetooth: on })
  toast(on ? 'Bluetooth is on' : 'Bluetooth is off')
  await wifi.load()
})
</script>

<template>
  <div id="radio-card" class="card" data-section="radio">
    <h2>Wi-Fi and Bluetooth</h2>
    <p class="muted small mt-1">With a network cable, this device does not need Wi-Fi. <em>Only for the setup hotspot</em> keeps the radio off until the device has no network.</p>
    <PageForm v-if="manage && w?.wifi_choice && w.wifi_present !== false" id="wr-form" class="mt-2" :submit="save">
      <label class="label" for="wr-choice">Wi-Fi</label>
      <select id="wr-choice" v-model="choice" class="field" name="wifi" autocomplete="off" @focus="field = true" @blur="field = false"><option value="on">On</option><option value="hotspot">Only for the setup hotspot</option><option value="off">Off, also without a network</option></select>
      <div class="row mt-2"><button id="wr-save" class="btn btn-primary" type="submit">Save</button></div>
    </PageForm>
    <div v-if="w" class="row mt-3"><span id="bt-state" class="flex-1">{{ bt === true ? 'Bluetooth is on.' : bt === false ? 'Bluetooth is off.' : `Bluetooth is not available: ${w.bluetooth_unavailable || 'no radio'}.` }}</span><button v-if="manage && typeof bt === 'boolean'" id="bt-toggle" class="btn" type="button" @click="toggleBluetooth">{{ bt ? 'Turn Bluetooth off' : 'Turn Bluetooth on' }}</button></div>
  </div>
</template>
