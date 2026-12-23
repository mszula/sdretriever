// Owns one HackRF.
import { HackrfRadio } from "./hackrf-radio.ts";
import { serve } from "./hardware-radio.ts";

serve(new HackrfRadio());
