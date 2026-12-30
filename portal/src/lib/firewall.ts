import { post } from './api'

/** The box undoes a firewall change unless this page says that it still has the connection. */
export async function confirmFirewall(): Promise<boolean> {
  for (let i = 0; i < 4; i++) {
    try { await post('/api/firewall/confirm', {}); return true } catch { await new Promise((r) => setTimeout(r, 3000)) }
  }
  return false
}
