// Words for what the TETRA decoder (dsp/src/tetra.rs) returns as numbers and keys.
import { tr } from "./i18n.ts";

export { country } from "./countries.ts";

const SERVICES: Record<string, string> = {
  get registration_required() { return tr("registration required"); },
  get deregistration_required() { return tr("deregistration required"); },
  get priority_cell() { return tr("priority cell"); },
  get never_minimum_mode() { return tr("no minimum mode"); },
  get migration() { return tr("migration between networks"); },
  get system_wide_services() { return tr("system-wide services"); },
  get voice() { return tr("voice"); },
  get circuit_data() { return tr("circuit-switched data"); },
  get reserved() { return tr("reserved"); },
  get packet_data() { return tr("packet data"); },
  get air_encryption() { return tr("air interface encryption"); },
  advanced_link: "advanced link",
};

export function serviceLabel(key: string): string {
  return SERVICES[key] ?? key;
}
