// Polish number agreement: 1 urządzenie, 2–4 urządzenia (but 12–14 urządzeń), 5+ urządzeń.

export function plural(n: number, one: string, few: string, many: string): string {
  if (n === 1) return one;
  const d = n % 10;
  const t = n % 100;
  return d >= 2 && d <= 4 && (t < 12 || t > 14) ? few : many;
}

/** The number with its word: "3 urządzenia". */
export function count(n: number, one: string, few: string, many: string): string {
  return `${n} ${plural(n, one, few, many)}`;
}
