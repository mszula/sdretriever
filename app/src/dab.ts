// DAB in words.
import type { DabService } from "./radio/protocol.ts";

export function dabKind(kind: DabService["kind"]): string {
  switch (kind) {
    case "dab+":
      return "DAB+";
    case "dab":
      return "DAB (MP2)";
    case "data":
      return "dane";
    default:
      return "";
  }
}
