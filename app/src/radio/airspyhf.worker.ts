// Owns one Airspy HF+.
import { AIRSPYHF_RADIO } from "./airspyhf-tuner.ts";
import { serve } from "./software-radio.ts";

serve(AIRSPYHF_RADIO);
