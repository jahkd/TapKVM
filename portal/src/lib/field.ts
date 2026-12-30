/** The attributes of a field for a technical value: no autofill, no capitals, no spelling marks. */
export const PLAIN = { autocomplete: 'off', autocapitalize: 'none', autocorrect: 'off', spellcheck: 'false' } as any
export const NUMBER = { type: 'number', step: '1', autocomplete: 'off', inputmode: 'numeric' } as any
/** The limits that the box sends, for a number field. */
export const limits = (l: Record<string, [number, number]> | undefined, key: string) => ({ min: l?.[key]?.[0], max: l?.[key]?.[1] })
/** A code from an authenticator app. */
export const CODE = { autocomplete: 'one-time-code', autocapitalize: 'none', autocorrect: 'off', spellcheck: 'false' } as any
