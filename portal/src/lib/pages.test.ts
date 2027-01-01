import { describe, expect, it } from 'vitest'
import { firstAllowed, fromOldLink, pages, resolvePage } from './pages'

const admin = ['dashboard.view', 'preview.view', 'users.view', 'system.manage', 'ssh.manage', 'logs.view', 'audit.view', 'files.read', 'compliance.view', 'settings.view']

describe('old links', () => {
  it.each([
    ['#system/storage', '/system/storage'],
    ['#dashboard', '/dashboard'],
    ['#settings', '/settings'],
    ['#compliance/fail2ban', '/compliance/fail2ban'],
  ])('%s opens %s', (hash, path) => expect(fromOldLink('/', hash)).toBe(path))

  it('leaves a section of a page and unknown names alone', () => {
    expect(fromOldLink('/system/jobs', '#updates')).toBeNull()
    expect(fromOldLink('/', '#nothing')).toBeNull()
    expect(fromOldLink('/', '')).toBeNull()
  })
})

describe('the page an address opens', () => {
  it('is the first sub-page when none is named or the name is unknown', () => {
    expect(resolvePage('/system', admin)).toBe('/system/shell')
    expect(resolvePage('/system/nothing', admin)).toBe('/system/shell')
    expect(resolvePage('/system/jobs', admin)).toBe('/system/jobs')
  })

  it('is one the account may open', () => {
    expect(resolvePage('/files', ['dashboard.view'])).toBe('/dashboard')
    expect(resolvePage('/settings/network', ['dashboard.view'])).toBe('/settings/security')
    expect(firstAllowed([])).toBe('/settings/security')
  })
})

it('has each page and sub-page of the menu once', () => {
  const all = pages.flatMap((p) => [p.name, ...(p.subs ?? []).map((s) => `${p.name}/${s.name}`)])
  expect(new Set(all).size).toBe(all.length)
  expect(all).toHaveLength(8 + 9 + 4 + 6)
})
