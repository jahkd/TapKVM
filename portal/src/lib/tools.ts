import { onScopeDispose, shallowRef } from 'vue'
import { api, post } from './api'
import { confirmDialog, toast } from './dialogs'
import { isQuiet } from './guard'
import { can, session } from './session'

/** The security and maintenance tools (D119). An install is the Fix of its security check. */
const TOOLS: Record<string, { check: string; perm: string; loss: string }> = {
  fail2ban: { check: 'fail2ban_on', perm: 'security.manage', loss: 'Repeated SSH password guesses will no longer be blocked.' },
  needrestart: { check: 'needrestart_on', perm: 'system.manage', loss: 'Services still running old libraries after an update will no longer be listed.' },
  'apt-listbugs': { check: 'listbugs_on', perm: 'system.manage', loss: 'Upgrades will no longer warn about known critical bugs.' },
  'libpam-tmpdir': { check: 'pam_tmpdir_on', perm: 'security.manage', loss: 'New login sessions will share /tmp again.' },
}
export type ToolName = 'fail2ban' | 'needrestart' | 'apt-listbugs' | 'libpam-tmpdir'

export const tools = shallowRef<any>(null)
/** Why the box could not tell which tools it has. */
export const toolsError = shallowRef('')
export async function loadTools(): Promise<any> {
  if (!can('dashboard.view')) { toolsError.value = 'Your account may not see this.'; return tools.value }
  try { tools.value = await api('/api/tools'); toolsError.value = '' } catch (e) {
    if (!tools.value && !isQuiet(e)) toolsError.value = (e as Error).message
    throw e
  }
  return tools.value
}
export const tool = (name: ToolName): any => tools.value?.tools?.[name] ?? {}
/** The text for a tool that is not there: a running package install says so. */
export const notInstalled = (): string => (tools.value?.busy ? 'installing…' : 'not installed')

export function toolButton(name: ToolName) {
  const t = tool(name), busy = !!tools.value?.busy
  return {
    shown: !!t.supported && can(TOOLS[name]!.perm),
    disabled: busy,
    primary: !t.installed && !busy,
    text: busy ? (t.installed ? 'Busy…' : 'Installing…') : t.installed ? 'Remove…' : 'Install',
  }
}

/** Installs or removes a tool, and waits until the root helper reports the change. */
export async function toggleTool(name: ToolName, after: () => unknown = () => {}): Promise<void> {
  const era = session.era
  if (tool(name).installed) {
    if (!(await confirmDialog(`${TOOLS[name]!.loss} The Security checks will show it as a warning until it is installed again.`, { title: `Remove ${name}?`, action: 'Remove', danger: true }))) return
    await post('/api/tools/remove', { tool: name })
    toast(`${name} removed`)
  } else {
    const mem = tools.value?.mem_mb
    if (name === 'fail2ban' && mem && mem < 1024
      && !(await confirmDialog(`fail2ban keeps about 30–40 MB of memory in use. This device has ${mem} MB in total.`, { title: 'Install fail2ban?', action: 'Install' }))) return
    await post('/api/compliance/fix', { id: TOOLS[name]!.check })
    toast(`Installing ${name}. On a small board this can take 15 minutes or more. You can leave this page.`)
    await loadTools()
    await after()
    for (let i = 0; i < 900 && tools.value?.busy; i++) {
      await new Promise((r) => setTimeout(r, 4000))
      if (era !== session.era) return
      await loadTools()
    }
    const ok = !!tool(name).installed
    toast(ok ? `${name} installed` : `${name} could not be installed. Security checks shows why.`, !ok)
  }
  await loadTools()
  await after()
}

/** Loads the tools with the page, and again while a package install runs (also after a reload of the page). */
export function useTools(after: () => unknown = () => {}) {
  let timer = 0
  let gone = false
  const load = async () => {
    clearTimeout(timer)
    await loadTools()
    if (gone) return
    await after()
    if (!gone && tools.value?.busy) timer = window.setTimeout(() => { load().catch(() => {}) }, 5000)
  }
  onScopeDispose(() => { gone = true; clearTimeout(timer) })
  return load
}
