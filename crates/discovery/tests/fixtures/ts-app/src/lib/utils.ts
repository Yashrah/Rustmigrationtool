/**
 * Rounds a price to whole cents.
 */
export function roundCents(amount: number): number {
  return Math.round(amount * 100) / 100;
}

export const clamp = (value: number, low: number, high: number): number =>
  Math.min(Math.max(value, low), high);
