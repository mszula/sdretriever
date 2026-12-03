// Morse code, for showing a beacon's name the way it sounds.
const CODE: Record<string, string> = {
  A: ".-", B: "-...", C: "-.-.", D: "-..", E: ".", F: "..-.", G: "--.", H: "....", I: "..", J: ".---", K: "-.-",
  L: ".-..", M: "--", N: "-.", O: "---", P: ".--.", Q: "--.-", R: ".-.", S: "...", T: "-", U: "..-", V: "...-",
  W: ".--", X: "-..-", Y: "-.--", Z: "--..", "0": "-----", "1": ".----", "2": "..---", "3": "...--", "4": "....-",
  "5": ".....", "6": "-....", "7": "--...", "8": "---..", "9": "----.",
};

/** "TST" as "−  ···  −" (middle dots and minus signs read better than ASCII). */
export function toMorse(text: string): string {
  return [...text.toUpperCase()]
    .map((c) => (CODE[c] ?? "?").replace(/\./g, "·").replace(/-/g, "−"))
    .join("  ");
}
