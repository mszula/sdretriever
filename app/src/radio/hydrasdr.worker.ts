// Owns one HydraSDR RFOne.
import { HYDRASDR_RADIO } from "./airspy-tuner.ts";
import { serve } from "./software-radio.ts";

serve(HYDRASDR_RADIO);
