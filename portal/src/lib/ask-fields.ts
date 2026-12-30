import AskFields from '@/components/AskFields.vue'
import { openDialog } from './ask'

export interface Field {
  name: string
  label: string
  kind?: 'text' | 'password' | 'number' | 'check' | 'select' | 'textarea'
  value?: string | number | boolean
  required?: boolean
  mono?: boolean
  /** A second field for the same secret, with this label. */
  repeat?: string
  options?: readonly (readonly [string, string])[]
  /** Rules and hints of the field: pattern, maxlength, data-rule, placeholder. */
  attrs?: Record<string, string | number | boolean>
  /** Show the field only when this is true. */
  when?: (values: Record<string, any>) => boolean
}
export interface AskOptions {
  title: string
  /** A name at the end of the title, in the fixed-width font. */
  code?: string
  text?: string
  fields?: Field[]
  action?: string
  check?: (values: Record<string, any>) => { name: string; message: string } | null | undefined
}
/** A dialog with fields. It returns the checked values, and rejects with "cancelled" when it closes. */
export const ask = (o: AskOptions) => openDialog<Record<string, any>>(AskFields, { ...o })
