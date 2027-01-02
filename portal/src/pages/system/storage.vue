<script setup lang="ts">
import { computed, reactive, shallowRef, useTemplateRef, watch } from 'vue'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import PageForm from '@/components/PageForm.vue'
import RestoreDialog from '@/components/RestoreDialog.vue'
import { download, ensureElevated, withRisk } from '@/lib/actions'
import { BACKGROUND, api, post } from '@/lib/api'
import { openDialog } from '@/lib/ask'
import { ask } from '@/lib/ask-fields'
import { confirmDialog, toast } from '@/lib/dialogs'
import { upload, viewFile } from '@/lib/files'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { usePaging, useServerPages } from '@/lib/paging'
import { loadLocations, useFolder } from '@/lib/locations'
import { BACKUP_KIND, SHARE_VERSIONS, fmtBytes, gbOf, shareProblem, wearNote } from '@/lib/pure.js'
import { can } from '@/lib/session'
import { refreshStatus, status } from '@/lib/status'

const manage = can('system.manage')
const maySeePlaces = can('settings.view|recording.manage')
const placesError = shallowRef('')
const readPlaces = async () => {
  if (!maySeePlaces) return
  try { await loadLocations(); placesError.value = '' } catch (e) { placesError.value = (e as Error).message }
}
const places = readPlaces()

// ---- USB drives
const usb = useLoad(() => api('/api/usb'), { perm: 'settings.view' })
const volumes = computed<any[]>(() => usb.data.value?.volumes ?? [])
const readUsb = guard(async () => { await Promise.all([usb.load(), readPlaces()]) })
const addDrive = guard(async (uuid: string) => { await post('/api/usb', { uuid }); toast('USB drive mounted for TapKVM'); await readUsb() })
const dropDrive = guard(async (uuid: string) => {
  if (!(await confirmDialog('It is unmounted and forgotten, but the files on it stay. You can then unplug it.', { title: 'Stop using this drive?', action: 'Stop using' }))) return
  await api(`/api/usb/${encodeURIComponent(uuid.replace(/-/g, '').toLowerCase())}`, { method: 'DELETE' })
  toast('Drive unmounted')
  await readUsb()
})

// ---- Network shares
const shares = useLoad(() => api('/api/shares'), { perm: 'settings.view' })
const shareList = computed<any[]>(() => shares.data.value?.shares ?? [])
const shareFrom = (s: any) => `${String(s.kind).toUpperCase()} ${s.kind === 'nfs' ? `${s.server}:${s.path}` : `//${s.server}/${s.path}`}${s.read_only ? ' (read-only)' : ''}`
const smb = (v: any) => v.kind === 'smb'
const nfs = (v: any) => v.kind === 'nfs'
const versions = (kind: 'smb' | 'nfs'): [string, string][] => [['', `Automatic (${kind === 'nfs' ? 'NFS 4' : 'SMB 3.0'})`], ...SHARE_VERSIONS[kind].map((x: string): [string, string] => [x, `${kind.toUpperCase()} ${x}`])]
const editShare = guard(async (old?: any) => {
  const s = old ?? { name: '', kind: 'smb', server: '', path: '', username: '', domain: '', version: '' }
  const asShare = (v: any) => ({ ...v, path: smb(v) ? v.path_smb : v.path_nfs, version: smb(v) ? v.version_smb : v.version_nfs, encrypt: smb(v) && v.version_smb !== '2.1' && !!v.encrypt })
  const v = asShare(await ask({
    title: `${old ? 'Edit' : 'Add'} network share`, action: old ? 'Save and remount' : 'Add and mount',
    fields: [
      { name: 'share_name', label: 'Name (folder under /mnt/tapkvm)', value: s.name, required: true, mono: true, attrs: { 'pattern': '[a-z0-9]{1,16}', 'data-rule': '1 to 16 lowercase letters or digits', 'readonly': !!old } },
      { name: 'kind', label: 'Type', kind: 'select', value: s.kind, options: [['smb', 'SMB (Windows, most NAS)'], ['nfs', 'NFS']] },
      { name: 'server', label: 'Server (name or IP address)', value: s.server, required: true, attrs: { maxlength: 253 } },
      { name: 'path_smb', label: 'Share name, optionally /sub-folder (e.g. backups or media/tapkvm)', value: s.kind === 'smb' ? s.path : '', required: true, when: smb, attrs: { maxlength: 255 } },
      { name: 'path_nfs', label: 'Exported path (e.g. /export/tapkvm)', value: s.kind === 'nfs' ? s.path : '', required: true, when: nfs, attrs: { maxlength: 255 } },
      { name: 'share_login', label: 'SMB user (empty = guest). Put the domain in its own field below, not in a DOMAIN\\user form.', value: s.username, when: smb, attrs: { maxlength: 64 } },
      { name: 'share_password', label: `SMB password${old ? ' (empty = keep the saved one)' : ''}`, kind: 'password', when: smb },
      { name: 'domain', label: 'SMB domain (optional)', value: s.domain, when: smb, attrs: { maxlength: 64 } },
      { name: 'version_smb', label: 'Protocol version', kind: 'select', value: s.kind === 'smb' ? s.version : '', options: versions('smb'), when: smb },
      { name: 'version_nfs', label: 'Protocol version', kind: 'select', value: s.kind === 'nfs' ? s.version : '', options: versions('nfs'), when: nfs },
      { name: 'read_only', label: 'Read-only', kind: 'check', value: !!s.read_only },
      { name: 'encrypt', label: 'Encrypt (SMB 3 only, the server must support it)', kind: 'check', value: !!s.encrypt, when: (x) => smb(x) && x.version_smb !== '2.1' },
    ],
    check: (x) => { const p = shareProblem(asShare(x)); return p && { ...p, name: ['path', 'version'].includes(p.name) ? `${p.name}_${x.kind}` : p.name } },
  }))
  const share = {
    name: v.share_name, kind: v.kind, server: v.server.trim(), path: v.path.trim(), username: smb(v) ? v.share_login.trim() : '', domain: smb(v) ? v.domain.trim() : '',
    version: v.version, read_only: v.read_only, encrypt: v.encrypt,
  }
  try {
    await post('/api/shares', { share, password: smb(v) && (!old || v.share_password) ? v.share_password : null })
    toast(`Share ${share.name} mounted at /mnt/tapkvm/${share.name}`)
  } finally { await Promise.all([shares.load(), readPlaces()]) }
})
const removeShare = guard(async (name: string) => {
  if (!(await confirmDialog('It is unmounted. Files on the server are not touched.', { title: `Remove share ${name}?`, action: 'Remove' }))) return
  await api(`/api/shares/${encodeURIComponent(name)}`, { method: 'DELETE' })
  toast('Share removed')
  await Promise.all([shares.load(), readPlaces()])
})

// ---- Backups
const backups = useLoad((poll) => api('/api/backups', poll ? BACKGROUND : {}), { perm: 'settings.view', every: (r: any) => (r.running ? 2000 : null) })
const bk = backups.data
const backupPages = usePaging<any>(() => bk.value?.backups)
const bkChip = computed<[string, string]>(() => {
  const r = bk.value
  if (!r) return ['…', '']
  if (r.running) return ['backing up…', '']
  return r.last_error ? ['last backup failed', 'err'] : [`${r.backups.length} backup${r.backups.length === 1 ? '' : 's'}`, 'ok']
})
const createBackup = guard(async () => { await post('/api/backups'); toast('Backing up in the background…'); await backups.load() })
const getBackup = guard(async (name: string) => { await ensureElevated(); download(`/api/backups/download?name=${encodeURIComponent(name)}`) })
const deleteBackup = guard(async (name: string) => {
  if (!(await confirmDialog(`Delete ${name}? You cannot get it back.`, { title: 'Delete backup', action: 'Delete', danger: true }))) return
  await post('/api/backups/delete', { name })
  toast('Backup deleted')
  await backups.load()
})
/** Only a backup that this device cannot open by itself needs the passphrase. */
const askPassphrase = async (): Promise<string> => (await ask({ title: 'Recovery passphrase', text: 'This backup was made on another device (or before a reinstall). Enter the recovery passphrase that was set there.', action: 'Continue', fields: [{ name: 'backup_passphrase', label: 'Recovery passphrase', kind: 'password', required: true }] })).backup_passphrase
async function review(plan: any) {
  const identity = await openDialog<'keep' | 'backup'>(RestoreDialog, { plan })
  await post('/api/backups/restore/apply', { token: plan.token, identity })
  toast('Restoring… The page reconnects in about a minute. Sign in again.')
}
const restoreBackup = guard(async (b: any) => {
  const passphrase = b.encrypted && !b.this_device ? await askPassphrase() : null
  await ensureElevated()
  toast('Checking the backup…')
  await review(await post('/api/backups/restore', { name: b.name, passphrase }))
})
const addInput = useTemplateRef<HTMLInputElement>('addInput')
const restoreInput = useTemplateRef<HTMLInputElement>('restoreInput')
const adding = shallowRef<number | null>(null)
const restoring = shallowRef<number | null>(null)
const addFile = guard(async () => {
  const f = addInput.value?.files?.[0]
  if (!f) throw new Error('Choose a .tapkvmbak file first')
  if (!/\.tapkvmbak$/i.test(f.name)) throw new Error('Only .tapkvmbak backups can be added')
  await ensureElevated() // before the bytes go out
  adding.value = 0
  try {
    const r = await upload('/api/backups/upload', f, (p) => { adding.value = p })
    toast(`Added to the list as ${r.name}`)
    addInput.value!.value = ''
  } finally { adding.value = null }
  await backups.load()
})
const restoreFile = guard(async () => {
  const f = restoreInput.value?.files?.[0]
  if (!f) throw new Error('Choose a backup file first')
  await ensureElevated()
  toast('Uploading and checking the backup…')
  const send = (headers = {}) => { restoring.value = 0; return upload('/api/system/restore', f, (p) => { restoring.value = p }, headers) }
  let plan: any
  try {
    try { plan = await send() } catch (e) {
      if (!/recovery passphrase/.test((e as Error).message)) throw e
      const pass = await askPassphrase()
      await ensureElevated()
      plan = await send({ 'X-Backup-Passphrase': pass })
    }
  } finally { restoring.value = null }
  await review(plan)
})
const setRecovery = guard(async () => {
  const v = await ask({ title: 'Recovery passphrase', text: 'At least 12 characters. Keep it somewhere safe (a password manager): without it, you cannot restore backups on another device. The page cannot show it again.', action: 'Set', fields: [{ name: 'recovery_passphrase', label: 'Recovery passphrase', kind: 'password', required: true, repeat: 'Repeat it', attrs: { minlength: 12 } }] })
  await post('/api/backups/recovery', { passphrase: v.recovery_passphrase })
  toast('Recovery passphrase set. It applies to new backups.')
  await backups.load()
})
const removeRecovery = guard(async () => {
  if (!(await confirmDialog('Remove the recovery passphrase? New backups will open only on this device.', { title: 'Remove passphrase', action: 'Remove', danger: true }))) return
  await post('/api/backups/recovery', { passphrase: null })
  toast('Recovery passphrase removed')
  await backups.load()
})
const last = computed<any>(() => status.value?.backup ?? {})
const bkRows = computed<[string, unknown][]>(() => [
  ['Schedule', last.value.schedule === 'off' ? 'off' : `${last.value.schedule} → ${last.value.dir} (keep ${last.value.keep})`],
  ['Last scheduled backup', last.value.last_scheduled ? fmtTime(last.value.last_scheduled) : 'never'],
  ['Last downloaded', last.value.last_download ? fmtTime(last.value.last_download) : 'never'], ['Last error', last.value.last_error],
])
const bkFolder = useFolder('tapkvm/backups')
const plan = reactive({ schedule: 'off', keep: 7 })
async function fillSchedule() {
  await places
  Object.assign(plan, { schedule: last.value.schedule ?? 'off', keep: last.value.keep || 7 })
  bkFolder.set(last.value.dir)
}
void fillSchedule()
async function saveSchedule() {
  await post('/api/backup/schedule', { schedule: plan.schedule, dir: bkFolder.dir(), keep: Number(plan.keep) })
  toast('Backup schedule saved')
  await Promise.all([refreshStatus(), backups.load()])
}

// ---- Recordings
// eslint-disable-next-line @typescript-eslint/no-use-before-define -- the list and its pages need each other
const rec = useLoad((poll) => api(`/api/recording?${filePages.query}`, poll ? BACKGROUND : {}), { perm: 'dashboard.view', every: (r: any) => (r.status.active ? 5000 : null), now: false })
const files = computed<any[]>(() => rec.data.value?.files ?? [])
const filePages = useServerPages(() => rec.data.value, () => rec.load(), { size: 50, rows: () => files.value.length })
void rec.load()
const recFolder = useFolder('tapkvm/recordings', { ram: true })
const minutes = shallowRef<number | ''>('')
let folderSet = false
watch(rec.data, async (r) => { await places; if (r && !folderSet) { folderSet = true; recFolder.set(r.dir) } })
const recProblem = computed(() => {
  const r = rec.data.value
  if (!r) return ''
  return [
    !recFolder.options.value.length && `No storage location to record to${placesError.value ? `: ${placesError.value}` : ''}.`,
    !r.dir_ok && `The saved folder ${r.dir} cannot be used: ${r.dir_error}`,
    r.status.last_error && !r.status.active && `Last recording stopped: ${r.status.last_error}`,
  ].filter(Boolean).join(' · ')
})
const again = () => new Promise((r) => setTimeout(r, 800)).then(rec.load)
async function startRecording() {
  await withRisk('/api/recording/start', { dir: recFolder.dir(), max_minutes: Number(minutes.value) || null })
  toast('Recording started')
  await again()
}
const stopRecording = guard(async () => { await post('/api/recording/stop'); toast('Recording stopped'); await again() })
const recUrl = (what: string, name: string) => `/api/recording/${what}?name=${encodeURIComponent(name)}`
const deleteRecording = guard(async (name: string) => {
  if (!(await confirmDialog(`Delete the recording ${name}? You cannot get it back.`, { title: 'Delete recording', action: 'Delete', danger: true }))) return
  await post('/api/recording/delete', { name })
  toast('Deleted')
  await rec.load()
})
const FOLDER = { 'maxlength': 200, 'pattern': '(?!.*\\.\\.).*', 'data-rule': 'A folder path without ".."', 'autocomplete': 'off', 'autocapitalize': 'none', 'autocorrect': 'off', 'spellcheck': 'false' } as any
</script>

<template>
  <div v-balance class="grid-forms">
    <div class="card" data-section="usb">
      <div class="row"><h2 class="!m-0">USB drives</h2><span class="flex-1" /><button id="usb-refresh" class="btn btn-sm" type="button" @click="readUsb">Refresh</button></div>
      <HintText>USB drives plugged into this device.<template #more><b>Use</b> mounts one for TapKVM at <code>/mnt/tapkvmusb/&lt;id&gt;</code>, now and whenever it is plugged in again. Nothing on it can run as a program. FAT, exFAT, NTFS, ext4, Btrfs and XFS work.</template></HintText>
      <DataTable id="usb-table" fold="mid" :heads="['Drive', 'Filesystem', 'Size', 'State', '']" :count="volumes.length" :state="usb.state.value" :error="usb.error.value" empty="No USB drive found. Plug one in and press Refresh.">
        <tr v-for="v in volumes" :key="v.uuid">
          <td>{{ v.label || v.model || v.uuid }}<div class="muted small">{{ v.model }} {{ v.dev ? `/dev/${v.dev}` : '' }}</div></td><td>{{ v.fs || '–' }}</td><td>{{ v.size_bytes ? gbOf(v.size_bytes) : '' }}</td>
          <td>
            <span v-if="!v.dev" class="chip">unplugged</span>
            <template v-else-if="v.added"><template v-if="v.mounted_at"><span class="chip ok">in use</span> <span class="muted small">{{ gbOf(v.free_bytes) }} free</span></template><span v-else class="chip err">not mounted</span></template>
            <span v-else class="chip">{{ v.mounted_at ? 'mounted by the system' : 'not used' }}</span>
          </td>
          <td class="actions"><template v-if="manage"><button v-if="v.added" class="btn btn-sm btn-danger" type="button" @click="dropDrive(v.uuid)">Stop using</button><button v-else-if="v.dev && v.fs" class="btn btn-sm" type="button" @click="addDrive(v.uuid)">Use</button></template></td>
        </tr>
      </DataTable>
    </div>
    <div class="card" data-section="shares">
      <div class="row"><h2 class="!m-0">Network shares</h2><span class="flex-1" /><button v-if="manage" id="sh-add" class="btn btn-sm" type="button" @click="editShare()">Add share…</button></div>
      <HintText>NFS or SMB (Windows/NAS) folders, mounted at <code>/mnt/tapkvm/&lt;name&gt;</code>, for scheduled backups or recordings.<template #more>Nothing on them can run as a program. The SMB password is kept only in a root-only file on the device.</template></HintText>
      <DataTable id="sh-table" fold="wide" :heads="['Name', 'Server', 'Mounted at', 'State', '']" :count="shareList.length" :state="shares.state.value" :error="shares.error.value" empty="No network shares yet. Use Add share to attach one.">
        <tr v-for="s in shareList" :key="s.name">
          <td class="font-mono">{{ s.name }}</td><td class="small">{{ shareFrom(s) }} · <span :class="{ muted: !s.encrypt }">{{ s.encrypt ? 'encrypted' : 'not encrypted' }}</span></td><td class="small font-mono">{{ s.mount_point }}</td>
          <td><template v-if="s.status?.mounted"><span class="chip ok">mounted</span> <span class="muted small">{{ gbOf(s.status.free_bytes) }} free of {{ gbOf(s.status.total_bytes) }}</span></template><span v-else class="chip err">not mounted</span></td>
          <td class="actions"><template v-if="manage"><button class="btn btn-sm" type="button" @click="editShare(s)">Edit</button><button class="btn btn-sm btn-danger" type="button" @click="removeShare(s.name)">Remove</button></template></td>
        </tr>
      </DataTable>
    </div>
    <div class="card wide" data-section="backups">
      <div class="row"><h2 class="!m-0">Backups</h2><span class="flex-1" /><span id="bk-chip" class="chip" :class="bkChip[1]">{{ bkChip[0] }}</span></div>
      <HintText>Users, devices, settings, audit trail, TLS certificate, config, Wi-Fi profiles and SSH policy in one file, encrypted with AES-256-GCM {{ !bk ? '' : bk.aes_hw ? '(this CPU does AES in hardware)' : '(in software on this CPU: slower, equally safe)' }}.<template #more>Scheduled backups are deleted after {{ bk?.max_age_days ?? 90 }} days. Backups you make here stay until you delete them.</template></HintText>
      <div class="row mt-2"><button v-if="manage" id="bk-create" class="btn btn-primary" type="button" :disabled="!!bk?.running" @click="createBackup">Back up now</button><span class="muted small">{{ bk?.running ? `A ${bk.running.kind} backup is being made (started ${fmtTime(bk.running.started)})…` : bk?.last_error ? `Last error: ${bk.last_error}` : '' }}</span></div>
      <p v-if="bk" class="small muted mt-1">Folder: {{ bk.dir }}</p>
      <DataTable id="bk-table" class="mt-2" fold="wide" :heads="['Made', 'Kind', 'TapKVM', 'Size', 'Opens', '']" :count="bk?.backups.length ?? 0" :state="backups.state.value" :error="backups.error.value" empty="No backups in this folder yet. Use Back up now, or set a schedule below.">
        <tr v-for="b in backupPages.rows" :key="b.name">
          <td>{{ fmtTime(b.created) }}<div class="muted small font-mono">{{ b.name }}</div></td><td>{{ (BACKUP_KIND as any)[b.kind] || b.kind }}</td><td>{{ b.version || '?' }}</td><td>{{ fmtBytes(b.size) }}</td>
          <td><span v-if="b.damaged" class="chip err">damaged</span><span v-else-if="!b.encrypted" class="chip warn">not encrypted (older)</span><template v-else-if="b.this_device">{{ b.recovery ? 'here, or with the passphrase' : 'only on this device' }}</template><template v-else-if="b.recovery">with its passphrase</template><span v-else class="chip err">only on the device that made it</span></td>
          <td class="actions"><template v-if="manage"><button class="btn btn-sm" type="button" @click="getBackup(b.name)">Download</button><button class="btn btn-sm btn-danger" type="button" @click="restoreBackup(b)">Restore</button><button class="btn btn-sm btn-danger" type="button" @click="deleteBackup(b.name)">Delete</button></template></td>
        </tr>
      </DataTable>
      <PageBar id="bk-pages" :p="backupPages" />
      <template v-if="manage">
        <h3>Add a backup to the list</h3>
        <HintText>A <code>.tapkvmbak</code> file you downloaded earlier, from this device or another one.<template #more>It is kept here like a backup made by hand (never deleted automatically) and can then be restored, downloaded or deleted from the list. A backup from another device needs its recovery passphrase to restore.</template></HintText>
        <div class="row"><input id="bk-up-file" ref="addInput" type="file" accept=".tapkvmbak" class="text-sm" aria-label="Backup file to add to the list"><button id="bk-up" class="btn" type="button" :disabled="adding !== null" @click="addFile">Add to list</button><progress v-if="adding !== null" max="100" :value="adding" aria-label="Upload progress" /></div>
      </template>
      <h3>Recovery passphrase</h3>
      <HintText>This device opens its own backups by itself.<template #more>To restore one on a new system disk or another device you need the recovery passphrase: set it now and keep it somewhere safe. A new passphrase applies to backups made from then on.</template></HintText>
      <div class="row"><span id="bk-rec" class="chip" :class="!bk ? '' : bk.recovery_set ? 'ok' : 'warn'">{{ !bk ? '…' : bk.recovery_set ? 'set' : 'not set: backups open only on this device' }}</span><template v-if="can('security.manage')"><button id="bk-rec-set" class="btn" type="button" @click="setRecovery">Set passphrase</button><button v-if="bk?.recovery_set" id="bk-rec-del" class="btn btn-danger" type="button" @click="removeRecovery">Remove</button></template></div>
      <template v-if="manage">
        <h3>Restore from a file</h3>
        <p class="muted small">A <code>.tapkvmbak</code> backup. The service restarts.</p>
        <div class="row"><input id="bk-file" ref="restoreInput" type="file" accept=".tapkvmbak" class="text-sm" aria-label="Backup file to restore"><button id="bk-restore" class="btn btn-danger" type="button" :disabled="restoring !== null" @click="restoreFile">Restore</button><progress v-if="restoring !== null" max="100" :value="restoring" aria-label="Upload progress" /></div>
      </template>
      <h3>Schedule</h3>
      <KeyValues id="bk-kv" :rows="bkRows" />
      <PageForm v-if="can('settings.manage')" id="bk-sched" class="mt-2" :submit="saveSchedule">
        <div class="row">
          <label class="small muted" for="bk-every">Schedule</label><select id="bk-every" v-model="plan.schedule" class="field"><option value="off">Off</option><option value="daily">Daily</option><option value="weekly">Weekly</option></select>
          <label class="small muted">keep the newest <input id="bk-keep" v-model="plan.keep" class="field w-16" name="keep" type="number" min="1" max="100" required data-setting="backup.keep" autocomplete="off" inputmode="numeric"> backups</label>
        </div>
        <div class="row mt-2">
          <div class="fld"><label class="small muted" for="bk-loc">Where</label><select id="bk-loc" v-model="bkFolder.f.loc" class="field"><option v-for="o in bkFolder.options.value" :key="o.path" :value="o.path" :disabled="o.off">{{ o.text }}</option></select></div>
          <div class="fld"><label class="small muted" for="bk-sub">Sub-folder</label><input id="bk-sub" v-model="bkFolder.f.sub" class="field" name="folder" v-bind="FOLDER"></div>
        </div>
        <p class="small muted mt-1">{{ bkFolder.line.value }}</p>
        <p class="muted small mt-1">A USB drive or network share is best: a backup on this device is lost with it. All backups (made here or on the schedule) go to this folder.</p>
        <div class="row mt-2"><button id="bk-save" class="btn btn-primary" type="submit">Save schedule</button></div>
      </PageForm>
    </div>
    <div class="card wide" data-section="recordings">
      <div class="row"><h2 class="!m-0">Recordings</h2><span class="flex-1" /><span id="rec-chip" class="chip" :class="{ err: rec.data.value?.status.active }">{{ !rec.data.value ? '…' : rec.data.value.status.active ? `recording ${fmtBytes(rec.data.value.status.bytes)}` : 'idle' }}</span></div>
      <HintText>The live stream is copied into <code>.mkv</code> files (H.264 + Opus, no re-encoding).<template #more>Where the files go: a USB drive, a network share, this device, or memory (up to 100 MB, lost at restart). On an SD card or eMMC, or an unknown disk, starting asks you to confirm the wear risk first. <b>Stop after</b>: 0 or empty records until you press Stop. The maximum is 1440 min (24 h).</template></HintText>
      <template v-if="can('recording.manage')">
        <PageForm id="rec-form" class="row mt-2" :submit="startRecording">
          <div class="fld"><label class="small muted" for="rec-loc">Where</label><select id="rec-loc" v-model="recFolder.f.loc" class="field"><option v-for="o in recFolder.options.value" :key="o.path" :value="o.path" :disabled="o.off">{{ o.text }}</option></select></div>
          <div class="fld"><label class="small muted" for="rec-sub">Sub-folder</label><input id="rec-sub" v-model="recFolder.f.sub" class="field" name="folder" v-bind="FOLDER"></div>
          <label class="small muted">Stop after <input id="rec-max" v-model="minutes" class="field w-20" name="minutes" type="number" min="0" max="1440" placeholder="no limit" data-setting="recording.max_minutes" autocomplete="off" inputmode="numeric"> min</label>
          <button id="rec-start" class="btn btn-primary" type="submit" :disabled="!recFolder.options.value.length">Start</button><button id="rec-stop" class="btn" type="button" @click="stopRecording">Stop</button>
        </PageForm>
        <p class="small muted mt-1">{{ recFolder.line.value }}</p>
        <p v-if="wearNote(recFolder.place.value)" class="small mt-1 text-amber-700 dark:text-amber-300">{{ wearNote(recFolder.place.value) }}</p>
      </template>
      <p v-if="recProblem" class="small mt-1 text-red-600">{{ recProblem }}</p>
      <DataTable id="rec-table" class="mt-2" fold="wide" :heads="['File', 'Size', 'Modified', '']" :count="files.length" :state="rec.state.value" :error="rec.error.value" empty="No recordings yet.">
        <tr v-for="f in files" :key="f.name"><td class="small font-mono">{{ f.name }}</td><td>{{ fmtBytes(f.size) }}</td><td>{{ fmtTime(f.modified) }}</td><td class="actions"><template v-if="can('recording.manage')"><button class="btn btn-sm" type="button" @click="viewFile({ title: f.name, url: recUrl('view', f.name), name: f.name, size: f.size })">Watch</button><button class="btn btn-sm" type="button" @click="download(recUrl('download', f.name))">Download</button><button class="btn btn-sm btn-danger" type="button" @click="deleteRecording(f.name)">Delete</button></template></td></tr>
      </DataTable>
      <PageBar id="rec-pages" :p="filePages" />
    </div>
  </div>
</template>
