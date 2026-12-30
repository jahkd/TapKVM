/** The strength of a Wi-Fi signal in percent as 1 to 4 bars. */
export const strength = (signal: number) => (signal > 75 ? 4 : signal > 50 ? 3 : signal > 25 ? 2 : 1)
