// Words for what the TETRA decoder (dsp/src/tetra.rs) returns as numbers and keys.
export { country } from "./countries.ts";

const SERVICES: Record<string, string> = {
  registration_required: "wymagana rejestracja",
  deregistration_required: "wymagane wyrejestrowanie",
  priority_cell: "komórka priorytetowa",
  never_minimum_mode: "bez trybu minimalnego",
  migration: "przechodzenie między sieciami",
  system_wide_services: "usługi w całej sieci",
  voice: "głos",
  circuit_data: "dane z komutacją łączy",
  reserved: "zarezerwowane",
  packet_data: "dane pakietowe",
  air_encryption: "szyfrowanie interfejsu radiowego",
  advanced_link: "advanced link",
};

export function serviceLabel(key: string): string {
  return SERVICES[key] ?? key;
}
