// Owns one Airspy R2 or Airspy Mini.
import { AIRSPY_RADIO } from "./airspy-tuner.ts";
import { serve } from "./software-radio.ts";

serve(AIRSPY_RADIO);
