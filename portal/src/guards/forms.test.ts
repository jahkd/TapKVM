import { expect, it } from 'vitest'
import { FORM_LIMITS } from '@/lib/pure.js'
import { type El, FORMS, controls, elements, formOf, inside, kindOf, sources } from './templates'

/** One rule for each field, form and label of the portal, read from the templates themselves. */
const key = (e: El) => e.attrs.id ?? e.attrs.name ?? ''
const say = (list: El[]) => list.map((e) => e.at)
// AskFields and the hidden partner write their own attributes: AskFields.test.ts checks what they render.
const own = controls.filter((e) => e.file !== 'components/AskFields.vue')
const OWN_ACCOUNT = ['components/SignIn.vue', 'components/ElevateDialog.vue', 'components/PasswordDialog.vue', 'components/SavedPassword.vue']

it('finds the fields', () => {
  expect(controls.length).toBeGreaterThan(130)
  expect(controls.find((e) => key(e) === 'lu')?.attrs.autocapitalize).toBe('none')
  expect(elements.filter((e) => FORMS.includes(e.tag)).length).toBeGreaterThan(25)
})

it('marks each password field for password managers', () => {
  const bad = own.filter((e) => {
    const ac = e.attrs.autocomplete ?? ''
    if (kindOf(e) === 'email' || ac.includes('email')) return true
    if ((ac.includes('current-password') || ac.includes('username')) && !OWN_ACCOUNT.includes(e.file)) return true
    if (kindOf(e) !== 'password') return false
    if (!/current-password|new-password|one-time-code/.test(ac)) return true
    // A secret of the device or of another system is never offered as the TapKVM sign-in. No program keeps a one-time code.
    if (OWN_ACCOUNT.includes(e.file) || ac === 'one-time-code') return false
    return e.attrs['data-lpignore'] !== 'true' || !('data-1p-ignore' in e.attrs) || !e.attrs.name || ['password', 'pass', 'pw', 'passphrase'].includes(e.attrs.name)
  })
  expect(say(bad)).toEqual([])
  const get = (id: string) => controls.find((e) => e.attrs.id === id)!.attrs
  expect(get('lu')).toMatchObject({ name: 'username', autocomplete: 'username', autocorrect: 'off', spellcheck: 'false' })
  expect(get('lp')).toMatchObject({ name: 'password', autocomplete: 'current-password' })
  expect(get('lt')).toMatchObject({ name: 'otp', autocomplete: 'one-time-code' })
})

it('leaves technical fields as typed', () => {
  const PERSONAL = /^(name|username|user|login|[fl]name|(full|first|last)_name)$|(^|[-_])(e?mail|phone|tel|address|city|zip|postal|country|org|organization)($|[-_])/
  const PROSE = ['ac-note', 'description', 'note', 'comment', 'script', 'kvm-text', 'accept_note']
  const bad: string[] = []
  for (const e of own.filter((x) => !OWN_ACCOUNT.includes(x.file))) {
    const kind = kindOf(e)
    if ([e.attrs.name, e.attrs.id].some((n) => n && PERSONAL.test(n))) bad.push(`${e.at}: the name looks like personal data to autofill`)
    if (['text', 'search', 'textarea', 'password', 'number'].includes(kind) && !('autocomplete' in e.attrs)) bad.push(`${e.at}: no autocomplete`)
    if (['text', 'search', 'textarea'].includes(kind) && !PROSE.includes(key(e)) && !('readonly' in e.attrs)
      && (e.attrs.autocapitalize !== 'none' || e.attrs.autocorrect !== 'off' || e.attrs.spellcheck !== 'false')) bad.push(`${e.at}: a phone changes what is typed`)
    if (kind === 'number' && !['numeric', 'decimal'].includes(e.attrs.inputmode ?? '')) bad.push(`${e.at}: no inputmode`)
    // The browser shows its own check or its own window for these.
    if (['url', 'email', 'tel', 'date', 'time', 'datetime-local', 'color', 'range', 'month', 'week'].includes(kind)) bad.push(`${e.at}: type ${kind}`)
  }
  expect(bad).toEqual([])
  const modes = { webhook_url: 'url', ntfy_url: 'url', smtp_url: 'url', target: 'url', 'tm-src': 'url', alert_to: 'email', alert_from: 'email', wol_broadcast: 'decimal' }
  for (const [name, mode] of Object.entries(modes)) {
    // In the template itself, or in the list of fields that a template goes through.
    const listed = Object.values(sources).some((src) => new RegExp(`name: '${name}'[^}]*mode: '${mode}'`).test(src))
    expect(listed || controls.find((e) => e.attrs.name === name || e.attrs.id === name)?.attrs.inputmode === mode, name).toBe(true)
  }
})

it('gives each field a label', () => {
  const labels = elements.filter((e) => e.tag === 'label')
  const target = (e: El) => e.attrs.for ?? e.attrs[':for']
  const bad = controls.filter((e) => {
    if ('hidden' in e.attrs || kindOf(e) === 'hidden') return false
    if (kindOf(e) === 'radio' && !e.parents.some((p) => p.tag === 'fieldset' && inside(p).some((x) => x.tag === 'legend'))) return true
    const id = e.attrs.id
    return !(e.parents.some((p) => p.tag === 'label') || 'aria-label' in e.attrs || 'aria-labelledby' in e.attrs || (id && labels.some((l) => l.file === e.file && target(l) === id)))
  })
  expect(say(bad)).toEqual([])
  const lost = labels.filter((l) => (target(l) ? !controls.some((e) => e.file === l.file && e.attrs.id === target(l)) : !inside(l).some((e) => controls.includes(e))))
  expect(say(lost)).toEqual([])
})

it('uses each id for one element', () => {
  const seen = new Map<string, El[]>()
  for (const e of elements) if (e.attrs.id && !e.attrs.id.startsWith('{')) seen.set(e.attrs.id, [...(seen.get(e.attrs.id) ?? []), e])
  // Two elements of which only one shows (v-if and v-else) can have the same id.
  const twice = [...seen.values()].filter((l) => l.filter((e) => !('v-else' in e.attrs || 'v-else-if' in e.attrs)).length > 1)
  expect(twice.map(say)).toEqual([])
})

it('says what each button in a form does, with one button that sends it', () => {
  const buttons = elements.filter((e) => e.tag === 'button')
  expect(say(buttons.filter((b) => formOf(b) && !['submit', 'button'].includes(b.attrs.type ?? '')))).toEqual([])
  expect(say(buttons.filter((b) => b.parents.some((p) => p.tag === 'button')))).toEqual([])
  const forms = elements.filter((e) => ['PageForm', 'form'].includes(e.tag) && e.file !== 'components/PageForm.vue')
  const wrong = forms.filter((f) => inside(f).filter((b) => b.tag === 'button' && b.attrs.type === 'submit' && formOf(b) === f && !('v-else' in b.attrs)).length !== 1)
  expect(say(wrong)).toEqual([])
})

it('sends a form through PageForm only, in the dialogs of the page', () => {
  const plain = elements.filter((e) => e.tag === 'form').map((e) => e.file)
  expect(plain).toEqual(['components/ConfirmHost.vue', 'components/PageForm.vue'])
  expect(elements.filter((e) => e.tag === 'dialog').map((e) => e.file)).toEqual(['components/ModalDialog.vue'])
  for (const [file, src] of Object.entries(sources)) {
    expect(src, file).not.toMatch(/\b(reportValidity|setCustomValidity|checkValidity|window\.print|showPopover|alert|confirm|prompt)\(|beforeunload|popover="/)
  }
})

it('checks a new password before it is sent', () => {
  const bad: string[] = []
  // A typing error in one of these shows as a failed test or a failed join: the Show box is enough.
  const STORED = ['smtp_password', 'mqtt_password', 'share_password', 'wifi_psk', 'backup_passphrase', 'kvm_text']
  for (const f of elements.filter((e) => FORMS.includes(e.tag))) {
    const news = inside(f).filter((e) => e.attrs.autocomplete === 'new-password' && kindOf(e) === 'password' && formOf(e) === f && f.file !== 'components/AskFields.vue')
    if (!news.length) continue
    if (!news.every((e) => e.attrs[':type']?.includes('?') || e.attrs.type?.includes('?'))) bad.push(`${news[0]!.at}: no Show box`)
    if (news.some((e) => STORED.includes(e.attrs.name ?? ''))) continue
    if (news.length < 2 || !sources[f.file]!.includes('samePassword(')) bad.push(`${news[0]!.at}: not typed twice and compared`)
  }
  expect(bad).toEqual([])
})

it('gives number fields the limits of the table', () => {
  const schema = FORM_LIMITS.schema as unknown as Record<string, [number, number]>
  const numbers = own.filter((e) => kindOf(e) === 'number')
  const bad: string[] = []
  for (const e of numbers) {
    if (!['1', 'any'].includes(e.attrs.step ?? '1')) bad.push(`${e.at}: step ${e.attrs.step} refuses values that the server takes`)
    const setting = e.attrs['data-setting']
    const lim = setting && schema[setting]
    if (lim) {
      const fixed = Number(e.attrs.min) === lim[0] && Number(e.attrs.max) === lim[1]
      if (!fixed) bad.push(`${e.at}: ${e.attrs.min}..${e.attrs.max}, the table says ${lim}`)
    } else if (!('min' in e.attrs) && !e.attrs['v-bind']?.includes('imits') && !e.attrs['v-bind']?.startsWith('attrs(')) bad.push(`${e.at}: no limits`)
  }
  expect(bad).toEqual([])
  const missing = Object.keys(schema).filter((k) => !Object.values(sources).some((s) => s.includes(k)))
  expect(missing).toEqual([])
  for (const [file, src] of Object.entries(sources)) expect(src, `${file}: an empty number is the default, not 0`).not.toMatch(/\.value\)? \|\| [01(]/)
})

it('counts the bytes of Wi-Fi names and passwords', () => {
  const wifi = own.filter((e) => ['w-ssid', 'w-pass', 'h-ssid', 'h-pass', 'ssid', 'pw'].includes(key(e)))
  expect(wifi.map(key).sort()).toEqual(['h-pass', 'h-ssid', 'pw', 'ssid', 'w-pass', 'w-ssid'])
  for (const e of wifi) {
    expect('data-maxbytes' in e.attrs || ['ssid', 'psk'].includes(e.attrs['data-check'] ?? ''), e.at).toBe(true)
    const rule = elements.find((x) => x.file === e.file && x.attrs.id && x.attrs.id === e.attrs['aria-describedby'])
    expect(rule?.text ?? '', e.at).toContain('bytes')
  }
  expect(say(own.filter((e) => ['32', '63'].includes(e.attrs.maxlength ?? '') && !('data-maxbytes' in e.attrs)))).toEqual([])
})

it('shows the text of a long tooltip on the page too', () => {
  const long = elements.filter((e) => (e.attrs.title?.length ?? 0) > 60 && !e.attrs.title!.startsWith('{'))
  expect(say(long.filter((e) => !e.attrs['aria-describedby']))).toEqual([])
})

it('keeps the text of a checkbox in one piece', () => {
  const split = elements.filter((e) => e.tag === 'label' && /(^| )check( |$)/.test(e.attrs.class ?? '')
    && inside(e).some((x) => ['b', 'code', 'i', 'a', 'em', 'strong'].includes(x.tag) && x.parents.at(-1) === e))
  expect(say(split)).toEqual([])
})
