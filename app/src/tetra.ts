// Words for what the TETRA decoder (dsp/src/tetra.rs) returns as numbers and keys.

/** Mobile country codes of the region; others show as the number. */
const COUNTRIES: Record<number, string> = {
  260: "Polska",
  262: "Niemcy",
  230: "Czechy",
  231: "Słowacja",
  232: "Austria",
  246: "Litwa",
  247: "Łotwa",
  248: "Estonia",
  250: "Rosja",
  255: "Ukraina",
  257: "Białoruś",
  238: "Dania",
  240: "Szwecja",
  244: "Finlandia",
  208: "Francja",
  234: "Wielka Brytania",
  204: "Holandia",
  206: "Belgia",
  214: "Hiszpania",
  222: "Włochy",
};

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

export function country(mcc: number): string {
  return COUNTRIES[mcc] ?? `kraj ${mcc}`;
}

export function serviceLabel(key: string): string {
  return SERVICES[key] ?? key;
}
