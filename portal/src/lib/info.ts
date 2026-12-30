import InfoDialog from '@/components/InfoDialog.vue'
import { openDialog } from './ask'

export interface Info { title: string; text?: string; secret?: string; after?: string; file?: { href: string; name: string; label: string }; more?: [string, string][] }
/** Shows a result and waits until the person closes it. */
export const showInfo = (info: Info) => openDialog(InfoDialog, { ...info }).catch(() => {})
