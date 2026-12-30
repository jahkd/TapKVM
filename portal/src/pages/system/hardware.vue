<script setup lang="ts">
import { computed } from 'vue'
import DataTable from '@/components/DataTable.vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import { download } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { encoderLimitText, fmtDisk, fmtMemMb } from '@/lib/pure.js'
import { can } from '@/lib/session'

const IF_TONE: Record<string, string> = { up: 'ok', dormant: 'warn', lowerlayerdown: 'warn' }
const ENC: Record<string, [string, string]> = { works: ['works', 'ok'], failed: ['does not work', 'err'], untested: ['not tested', ''] }
const { data: hw, state, error, load } = useLoad(() => api('/api/system/hardware'), { perm: 'dashboard.view' })
const enc = useLoad(() => api('/api/system/encoders'), { perm: 'dashboard.view', every: (v: any) => (v.testing ? 2000 : null) })
const testAgain = guard(async () => { enc.show(await post('/api/system/encoders/test', {})) })
const list = (name: string) => computed<any[]>(() => hw.value?.[name] ?? [])
const [memory, nets, disks, pci, usb, video, sound, power, sensors] = ['memory_modules', 'interfaces', 'disks', 'pci', 'usb', 'capture', 'sound', 'power', 'sensors'].map(list) as [any, any, any, any, any, any, any, any, any]

const system = computed<[string, unknown][]>(() => {
  const h = hw.value
  if (!h) return []
  const s = h.system || {}, f = h.firmware || {}, c = h.cpu_clock || {}
  return [
    ['Model', s.model], ['Maker', f.vendor], ['Board', f.board], ['Board profile', s.board], ['Serial number', f.serial],
    ['Processor', s.cpu_model ? `${s.cpu_model} (${s.cores} core${s.cores === 1 ? '' : 's'}, ${s.arch})` : `${s.cores} cores, ${s.arch}`],
    ['CPU clock', c.max_mhz ? `${c.now_mhz ?? '?'} MHz now, ${c.min_mhz ?? '?'}–${c.max_mhz} MHz${c.governor ? `, ${c.governor}` : ''}` : null],
    ['Memory', h.memory_mb ? `${h.memory_mb} MB` : null],
    ['Firmware', f.firmware], ['Starts with', f.boot],
    ['Operating system', s.os], ['Kernel', s.kernel], ['Name', s.hostname], ['TapKVM', s.version],
  ]
})
const bluetooth = computed<[string, unknown][]>(() => (hw.value?.bluetooth ?? []).map((b: any) => [`Bluetooth ${b.name}`, [b.address, b.bus && `on ${b.bus}`].filter(Boolean).join(' ') || 'present']))
const powerText = (p: any) => [p.status, p.percent != null ? `${p.percent} %` : null, p.online == null ? null : p.online ? 'connected' : 'not connected'].filter(Boolean).join(', ') || '–'
const encoders = computed(() => {
  const v = enc.data.value
  if (!v) return []
  return [
    ...(v.encoders ?? []).map((e: any) => ({ name: e.name, sub: [e.element, e.device].filter(Boolean).join(', '), chip: ENC[e.state] ?? ENC.untested!, used: e.selected, why: e.reason || (e.hardware ? '' : 'Encodes on the processor') })),
    ...(v.missing ?? []).map((m: any) => ({ name: m.name, sub: '', chip: ['no encoder', 'warn'], used: false, why: m.reason })),
  ]
})
</script>

<template>
  <div v-balance class="grid-forms">
    <div class="card wide" data-section="device">
      <div class="row flex-wrap"><h2 class="!m-0">This device</h2><span class="flex-1" /><button id="hw-refresh" class="btn btn-sm" type="button" @click="load">Refresh</button><button id="hw-download" class="btn btn-sm" type="button" @click="download('/api/system/hardware/download')">Download (JSON)</button></div>
      <p v-if="hw && !hw.ids_shown" class="muted small mt-1">Hardware addresses and serial numbers are shown to people who manage the network or the system.</p>
      <KeyValues id="hw-sys" class="mt-2" :rows="system" />
      <DataTable id="hw-mem" class="mt-2" :heads="['Memory slot', 'Size', 'Kind', 'Speed', 'Maker', 'Part', 'Serial number']" :count="memory.length" :state="state" :error="error" empty="Memory modules are listed on systems that describe them (PCs, with the system helper running). A single-board computer has its memory soldered on.">
        <tr v-for="(m, i) in memory" :key="i"><td>{{ m.slot }}</td><td>{{ fmtMemMb(m.size_mb) }}</td><td>{{ m.kind || '–' }}</td><td>{{ m.speed_mhz ? `${m.speed_mhz} MHz` : '–' }}</td><td>{{ m.maker || '–' }}</td><td class="font-mono">{{ m.part || '–' }}</td><td class="font-mono">{{ m.serial || '–' }}</td></tr>
      </DataTable>
      <p class="muted small mt-2">The job <RouterLink to="/system/jobs">Watch for hardware changes</RouterLink> writes to the audit trail when an interface, disk, PCI, video or sound device appears or goes.</p>
    </div>
    <div class="card wide" data-section="network">
      <h2>Network interfaces</h2>
      <DataTable id="hw-net" fold="mid" :heads="['Interface', 'Kind', 'State', 'Addresses', 'Hardware address', 'Speed', 'Driver']" :count="nets.length" :state="state" :error="error" empty="No network interfaces found.">
        <tr v-for="i in nets" :key="i.name"><td class="font-mono">{{ i.name }}</td><td>{{ i.kind }}</td><td><span class="chip" :class="IF_TONE[i.state]">{{ i.state }}</span></td><td class="font-mono"><template v-if="i.addresses?.length"><div v-for="a in i.addresses" :key="a">{{ a }}</div></template><template v-else>–</template></td><td class="font-mono">{{ i.mac || '–' }}</td><td>{{ i.speed_mbps ? `${i.speed_mbps} Mbit/s` : '–' }}</td><td>{{ [i.driver, i.bus].filter(Boolean).join(' on ') || '–' }}</td></tr>
      </DataTable>
      <KeyValues id="hw-bt" class="mt-2" :rows="bluetooth" />
    </div>
    <div class="card wide" data-section="storage">
      <h2>Storage devices</h2>
      <p class="muted small">SD cards, eMMC, NVMe (M.2 / PCIe), SATA and USB disks. Their condition is on <RouterLink to="/system/health">Health</RouterLink>.</p>
      <DataTable id="hw-disks" fold="mid" :heads="['Device', 'Kind', 'Model', 'Size', 'Connected by', 'Serial number', 'Mounted at']" :count="disks.length" :state="state" :error="error" empty="No disks found.">
        <tr v-for="d in disks" :key="d.name"><td class="font-mono">{{ d.name }}</td><td>{{ d.kind }}{{ d.removable ? ' (removable)' : '' }}</td><td>{{ d.model || '–' }}</td><td>{{ fmtDisk(d.size_bytes) }}</td><td>{{ d.connection || '–' }}</td><td class="font-mono">{{ d.serial || '–' }}</td><td class="font-mono"><template v-if="d.mounts?.length"><div v-for="m in d.mounts" :key="m">{{ m }}</div></template><template v-else>–</template></td></tr>
      </DataTable>
    </div>
    <div class="card wide" data-section="pci">
      <h2>PCI / PCIe devices</h2>
      <p v-if="pci.length && !hw?.pci_named" class="muted small">Names are missing because this system has no pci.ids list (package hwdata or pciutils). The numbers identify each device.</p>
      <DataTable id="hw-pci" fold="mid" :heads="['Slot', 'What', 'Maker', 'Device', 'ID', 'Driver']" :count="pci.length" :state="state" :error="error" empty="This board has no PCI bus.">
        <tr v-for="p in pci" :key="p.slot"><td class="font-mono">{{ p.slot }}</td><td>{{ p.class }}</td><td>{{ p.vendor || '–' }}</td><td>{{ p.device || '–' }}</td><td class="font-mono">{{ p.vendor_id }}:{{ p.device_id }}</td><td>{{ p.driver || '–' }}</td></tr>
      </DataTable>
    </div>
    <div class="card wide" data-section="usb">
      <h2>USB devices</h2>
      <DataTable id="hw-usb" :heads="['Port', 'Device', 'Maker', 'ID', 'Speed']" :count="usb.length" :state="state" :error="error" empty="Nothing is plugged into the USB ports.">
        <tr v-for="u in usb" :key="u.port"><td class="font-mono">{{ u.port }}</td><td>{{ u.product || '–' }}</td><td>{{ u.manufacturer || '–' }}</td><td class="font-mono">{{ u.vendor_id }}:{{ u.product_id }}</td><td>{{ u.speed || '–' }}</td></tr>
      </DataTable>
    </div>
    <div class="card wide" data-section="video">
      <h2>Video and sound devices</h2>
      <p class="muted small">Capture boards, HDMI bridge chips, cameras, hardware encoders and sound cards.</p>
      <DataTable id="hw-video" :heads="['Video device', 'Name', 'Driver']" :count="video.length" :state="state" :error="error" empty="No video devices found.">
        <tr v-for="c in video" :key="c.name"><td class="font-mono">{{ c.name }}</td><td>{{ c.label || '–' }}</td><td>{{ c.driver || '–' }}</td></tr>
      </DataTable>
      <DataTable id="hw-sound" class="mt-2" :heads="['Sound card', 'Name', 'Driver']" :count="sound.length" :state="state" :error="error" empty="No sound cards found.">
        <tr v-for="c in sound" :key="c.index"><td class="font-mono">{{ c.index }}: {{ c.id }}</td><td>{{ c.name || '–' }}</td><td>{{ c.driver || '–' }}</td></tr>
      </DataTable>
    </div>
    <div class="card wide" data-section="encoders">
      <div class="row flex-wrap"><h2 class="!m-0">Video encoders</h2><span class="flex-1" /><span v-if="enc.data.value?.testing" class="chip warn">testing…</span><button v-if="can('settings.manage')" id="ve-test" class="btn btn-sm" type="button" :disabled="enc.data.value?.testing" @click="testAgain">Test again</button></div>
      <HintText>TapKVM tests each encoder with a short video and uses the first one that works.<template #more>On a PC, TapKVM also measures once how fast the encoder is. A busy computer can give a result that is too low. Test again after you install a driver, or when the computer has less to do. TapKVM keeps the better result of each size. The test can disturb the picture for some seconds. TapKVM does not install graphics drivers.</template></HintText>
      <DataTable id="ve-table" :heads="['Encoder', 'State', 'Why']" :count="encoders.length" :state="enc.state.value" :error="enc.error.value" empty="No encoder is tested yet.">
        <tr v-for="(e, i) in encoders" :key="i"><td>{{ e.name }}<div class="muted small font-mono">{{ e.sub }}</div></td><td><span class="chip" :class="e.chip[1]">{{ e.chip[0] }}</span> <span v-if="e.used" class="chip ok">in use</span></td><td class="small">{{ e.why || '–' }}</td></tr>
      </DataTable>
      <p v-if="enc.data.value" id="ve-limit" class="small mt-2">{{ encoderLimitText(enc.data.value) }}</p>
      <ul v-if="enc.data.value?.notes?.length" class="small muted mt-2 list-disc pl-5"><li v-for="n in enc.data.value.notes" :key="n">{{ n }}</li></ul>
    </div>
    <div class="card wide" data-section="power">
      <h2>Power</h2>
      <DataTable id="hw-power" :heads="['Supply', 'Kind', 'State']" :count="power.length" :state="state" :error="error" empty="This system reports no battery or power input.">
        <tr v-for="p in power" :key="p.name"><td class="font-mono">{{ p.name }}</td><td>{{ p.kind }}</td><td>{{ powerText(p) }}</td></tr>
      </DataTable>
    </div>
    <div class="card wide" data-section="sensors">
      <h2>Sensors</h2>
      <DataTable id="hw-sensors" :heads="['Sensor', 'Reading', 'What']" :count="sensors.length" :state="state" :error="error" empty="This system reports no temperature, fan or voltage sensors.">
        <tr v-for="(x, i) in sensors" :key="i"><td>{{ x.chip }} <span class="muted">{{ x.label }}</span></td><td>{{ x.value }} {{ x.unit }}</td><td>{{ x.kind }}</td></tr>
      </DataTable>
    </div>
  </div>
</template>
