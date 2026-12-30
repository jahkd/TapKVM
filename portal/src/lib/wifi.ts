import { api } from './api'
import { useLoad } from './load'

/** The state of the radios: the Wi-Fi, radio and hotspot cards share it. */
export const useWifi = () => useLoad(() => api('/api/wifi'), { perm: 'settings.view' })
