<script setup lang="ts">
import { computed, reactive, shallowRef, useTemplateRef, watch } from 'vue'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import KeyValues from '@/components/KeyValues.vue'
import PageForm from '@/components/PageForm.vue'
import { download, ensureElevated } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { type Field, ask } from '@/lib/ask-fields'
import { confirmDialog, toast } from '@/lib/dialogs'
import { dropFile, fileUrl } from '@/lib/files'
import { guard } from '@/lib/guard'
import { showInfo } from '@/lib/info'
import { useLoad } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { can, session } from '@/lib/session'
import { clock } from '@/lib/status'

const mayManage = can('ssh.manage')
const users = useLoad(() => api('/api/ssh/users'), { perm: 'ssh.manage', now: session.elevatedUntil > Date.now() })
// Opening the page never asks for the code: the card offers to unlock.
const locked = computed(() => mayManage && !users.data.value && session.elevatedUntil <= clock.value)
const list = computed<any[]>(() => users.data.value?.users ?? [])
const userPages = usePaging(() => list.value)
const unlock = guard(async () => { await ensureElevated(); await users.load() })
watch(locked, (l) => { if (!l && !users.data.value) void users.load() })

const PASSWORD: Field = { name: 'linux_password', label: '', kind: 'password', repeat: 'Repeat the password', attrs: { 'minlength': 8, 'maxlength': 256, 'pattern': '[^:\\r\\n]*', 'data-rule': 'No colon or line break', 'data-maxbytes': 256 } }

// ---- SSH keys of one account
const keysOf = shallowRef('')
const keys = shallowRef<any>(null)
const keyPages = usePaging<any>(() => keys.value?.keys, { key: () => keysOf.value })
const keyText = shallowRef('')
const keyFile = useTemplateRef<HTMLInputElement>('keyFile')
const loadKeys = guard(async (user: string) => {
  const r = await api(`/api/ssh/keys?user=${encodeURIComponent(user)}`)
  keysOf.value = user
  keys.value = r
})
const rowClick = (e: MouseEvent, name: string) => { if (!(e.target as Element).closest('button, input, label')) void loadKeys(name) }
const readKeyFile = async () => { const f = keyFile.value?.files?.[0]; if (f) keyText.value = (await f.text()).trim() }
async function addKeys() {
  const r = await post('/api/ssh/keys', { user: keysOf.value, key: keyText.value })
  keyText.value = ''
  if (keyFile.value) keyFile.value.value = ''
  toast(r.added.length ? `Added ${r.added.length} key(s)` : 'Key was already present')
  await Promise.all([loadKeys(keysOf.value), users.load()])
}
const removeKey = guard(async (fingerprint: string) => {
  const user = keysOf.value
  if (!(await confirmDialog(`Remove key ${fingerprint} from ${user}?`, { title: 'Remove SSH key', action: 'Remove', danger: true }))) return
  await post('/api/ssh/keys/delete', { user, fingerprint })
  toast('Key removed')
  await Promise.all([loadKeys(user), users.load()])
})
const downloadKeys = guard(async () => { await ensureElevated(); download(`/api/ssh/keys/download?user=${encodeURIComponent(keysOf.value)}`) })
const generate = guard(async () => {
  const user = keysOf.value
  await ensureElevated()
  const v = await ask({
    title: 'Generate a keypair for', code: user, action: 'Generate',
    text: 'The device generates the key in RAM. The private key is shown once and then deleted. The passphrase is applied on the device and never stored or logged.',
    fields: [
      { name: 'key_type', label: 'Key type', kind: 'select', value: 'ed25519', options: [['ed25519', 'Ed25519 (recommended)'], ['ecdsa-p256', 'ECDSA P-256'], ['ecdsa-p384', 'ECDSA P-384'], ['rsa-3072', 'RSA 3072 (older clients)'], ['rsa-4096', 'RSA 4096 (slow to generate on small boards)']] },
      { name: 'comment', label: 'Comment', attrs: { placeholder: `${user}@tapkvm` } },
      { name: 'key_passphrase', label: 'Passphrase (recommended, empty = none, 8 to 128 characters)', kind: 'password', repeat: 'Passphrase again', attrs: { minlength: 8, maxlength: 128 } },
      { name: 'authorize', label: 'Add the key to authorized_keys', kind: 'check', value: true },
    ],
  })
  const r = await post('/api/ssh/keygen', { user, comment: v.comment, authorize: v.authorize, key_type: v.key_type, passphrase: v.key_passphrase || '' })
  const name = `${r.file_name || 'id_key'}_${user}`
  const href = fileUrl(new Blob([r.private_key], { type: 'text/plain' }), name)
  await Promise.all([loadKeys(user), users.load()])
  await showInfo({
    title: 'New keypair',
    text: `Save the private key now: it will not be shown again. ${r.encrypted ? 'It is protected by your passphrase.' : 'It has no passphrase: keep it somewhere safe.'}`,
    file: { href, name, label: 'Download private key' },
    more: [['Public key', r.public_key]],
    after: `Fingerprint ${r.fingerprint}${r.authorized ? ', added to authorized_keys' : ''}. On your computer: chmod 600 ${name}, then ssh -i ${name} ${user}@${location.hostname}`,
  })
  dropFile(href)
})

// ---- Accounts
const addUser = guard(async () => {
  const v = await ask({
    title: 'Add Linux user', action: 'Create',
    fields: [
      { name: 'linux_name', label: 'Name (lowercase)', required: true, attrs: { 'pattern': '[a-z_][a-z0-9_\\-]{0,31}', 'data-rule': 'Starts with a lowercase letter or _, then up to 31 lowercase letters, digits, _ and -' } },
      { ...PASSWORD, label: 'Password (empty = key-only login, 8 to 256 characters, no colon)' },
      { name: 'sudo', label: 'Member of sudo', kind: 'check' },
    ],
  })
  await post('/api/linux-users', { name: v.linux_name, password: v.linux_password || null, sudo: v.sudo })
  toast('User created')
  await users.load()
})
const setPassword = guard(async (name: string) => {
  const v = await ask({ title: 'Set Linux password for', code: name, action: 'Set password', fields: [{ ...PASSWORD, label: 'New password (8 to 256 characters, no colon)', required: true }] })
  await post('/api/linux-users/password', { name, password: v.linux_password })
  toast('Password set')
})
const removeUser = guard(async (name: string) => {
  const v = await ask({ title: 'Delete Linux user', code: name, action: 'Delete', fields: [{ name: 'remove_home', label: 'Also delete the home directory', kind: 'check' }] })
  const gone = await post('/api/linux-users/delete', { name, remove_home: v.remove_home })
  if (keysOf.value === name) { keysOf.value = ''; keys.value = null }
  toast(gone.warning || 'User deleted', !!gone.warning)
  await users.load()
})
const setSudo = guard(async (u: any, box: HTMLInputElement) => {
  const nopasswd = box.checked
  try {
    await post('/api/linux-users/sudo', { name: u.name, nopasswd })
    toast(`Passwordless sudo ${nopasswd ? 'on' : 'off'} for ${u.name}`)
  } catch (e) { box.checked = u.nopasswd; throw e } finally { await users.load() }
})

// ---- SSH server
const sshd = computed<any>(() => users.data.value?.sshd ?? {})
const form = reactive({ password_auth: false, root_login: 'prohibit-password' })
watch(sshd, (s) => {
  form.password_auth = !!s.password_auth
  if (s.root_login) form.root_login = s.root_login === 'without-password' ? 'prohibit-password' : s.root_login
})
const sshdRows = computed<[string, unknown][]>(() => (users.data.value ? [['Password login', sshd.value.password_auth == null ? '?' : sshd.value.password_auth ? 'allowed' : 'off'], ['Root login', sshd.value.root_login], ['Port', sshd.value.port]] : []))
async function saveSshd() {
  await post('/api/ssh/settings', { ...form })
  toast('SSH settings applied')
  await users.load()
}
</script>

<template>
  <div v-balance class="grid-forms">
    <div class="card wide" data-section="users">
      <div class="row"><h2 class="!m-0">Linux users &amp; SSH keys</h2><span class="flex-1" /><button v-if="mayManage" id="lx-add" class="btn btn-sm" type="button" @click="addUser">Add Linux user…</button></div>
      <p v-if="locked" class="mt-2"><button id="lx-unlock" class="btn btn-sm" type="button" @click="unlock">Unlock to show Linux users</button> <span class="muted small">Needs your authenticator code (or password).</span></p>
      <DataTable v-else id="lx-table" class="mt-2" fold="wide" :heads="['User', 'UID', 'Home', 'sudo', 'Passwordless sudo', 'SSH keys', '']" :count="list.length" :state="mayManage ? users.state.value : 'denied'" :error="users.error.value" empty="No Linux login accounts found.">
        <tr v-for="u in userPages.rows" :key="u.name" class="clickable" @click="rowClick($event, u.name)">
          <td class="font-mono">{{ u.name }}</td><td>{{ u.uid }}</td><td class="small font-mono">{{ u.home }}</td><td>{{ u.sudo ? 'yes' : '–' }}</td>
          <td><template v-if="u.uid === 0">–</template><label v-else class="check"><input type="checkbox" :aria-label="`Passwordless sudo for ${u.name}`" :checked="u.nopasswd" @change="setSudo(u, $event.target as HTMLInputElement)"> {{ u.nopasswd ? 'on' : 'off' }}</label></td>
          <td>{{ u.keys }}</td>
          <td class="actions"><button class="btn btn-sm" type="button" @click="loadKeys(u.name)">Keys</button><button class="btn btn-sm" type="button" @click="setPassword(u.name)">Set password</button><button v-if="u.uid >= 1000" class="btn btn-sm btn-danger" type="button" @click="removeUser(u.name)">Delete</button></td>
        </tr>
      </DataTable>
      <PageBar id="lx-pages" :p="userPages" />
    </div>
    <div v-if="keys" id="keys-card" class="card wide" data-section="keys">
      <div class="row"><h2 class="!m-0">SSH keys of <span class="font-mono">{{ keysOf }}</span></h2><span class="flex-1" /><button id="keys-download" class="btn btn-sm" type="button" @click="downloadKeys">Download authorized_keys</button><button id="keys-gen" class="btn btn-sm" type="button" @click="generate">Generate keypair…</button></div>
      <DataTable id="keys-table" class="mt-2" fold="wide" :heads="['Type', 'Fingerprint', 'Comment', 'Options', '']" :count="keys.keys.length" :empty="`No keys in ${keys.path}`">
        <tr v-for="k in keyPages.rows" :key="k.fingerprint"><td class="small font-mono">{{ k.type }}</td><td class="small font-mono">{{ k.fingerprint }}</td><td>{{ k.comment }}</td><td class="small muted font-mono">{{ k.options }}</td><td class="actions"><button class="btn btn-sm btn-danger" type="button" @click="removeKey(k.fingerprint)">Remove</button></td></tr>
      </DataTable>
      <PageBar id="keys-pages" :p="keyPages" />
      <PageForm id="keys-add" class="mt-3" :submit="addKeys">
        <label class="label" for="keys-text">Add public keys: paste them or choose a .pub file</label>
        <textarea id="keys-text" v-model="keyText" class="field w-full font-mono text-xs" name="keys" rows="3" placeholder="ssh-ed25519 AAAA… user@host" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false" />
        <div class="row mt-2"><input id="keys-file" ref="keyFile" type="file" accept=".pub,text/plain" class="text-sm" aria-label="Public key file (.pub)" @change="readKeyFile"><span class="flex-1" /><button class="btn btn-primary" type="submit">Add key</button></div>
      </PageForm>
    </div>
    <div v-if="mayManage" class="card wide" data-section="server">
      <h2>SSH server</h2>
      <KeyValues id="sshd-kv" :rows="sshdRows" />
      <PageForm id="sshd-form" class="mt-3" :submit="saveSshd">
        <label class="check"><input id="sshd-pw" v-model="form.password_auth" type="checkbox"> Allow password login</label>
        <label class="label" for="sshd-root">Root login</label>
        <select id="sshd-root" v-model="form.root_login" class="field"><option value="prohibit-password">keys only (prohibit-password)</option><option value="no">no</option><option value="yes">yes (password or key)</option></select>
        <p class="muted small mt-2">Turning password login off is refused until at least one user has an SSH key. Existing sessions stay connected.</p>
        <p class="mt-2"><button class="btn btn-primary" type="submit" :disabled="!users.data.value">Apply</button></p>
      </PageForm>
    </div>
  </div>
</template>
