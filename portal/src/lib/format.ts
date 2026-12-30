export const fmtTime = (unix?: number | null): string => (unix ? new Date(unix * 1000).toLocaleString() : '–')
export const fmtMs = (ms: number): string => new Date(ms).toLocaleString()
