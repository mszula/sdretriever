// Owns one RTL-SDR stick.
import { RTLSDR_RADIO } from "./rtlsdr-tuner.ts";
import { serve } from "./software-radio.ts";

serve(RTLSDR_RADIO);
