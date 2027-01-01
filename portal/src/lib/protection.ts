/** What the dashboard says about the copy protection of the HDMI source (D258). `null`: no line. */
export function copyProtection(state: string, i: { backend: string, protected?: boolean | null }): string | null {
  if (i.protected) return 'Protected (HDCP): turn HDCP off on the source'
  if (state !== 'locked' || i.backend === 'test') return null
  if (i.protected === false) return 'Not protected'
  return i.backend === 'tc358743' ? 'Not known yet' : 'The capture device does not tell'
}
