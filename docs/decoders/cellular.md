# Cellular

Part of [Decoders](../decoders.md), which says how to run the examples and what each decoder was checked on.

| Signal | Source | Example |
|---|---|---|
| LTE carriers, cell IDs, FDD or TDD from PSS and SSS | `lte.rs` | `lte` |
| LTE MIB and SIB1: bandwidth, operator, TAC, cell, band, a TDD cell's frame | `lte_cell.rs`, `turbo.rs` | `lte_cell -- FILE.cs8 801 20e6 796` |
| LTE public warnings: earthquake and tsunami alerts (ETWS), and those of CMAS, WEA and EU-Alert with their text | `lte_warnings.rs`, `lte_cell.rs`, `cbs.rs` | `lte_cell`, on a recording of a second or more |
| 5G NR: cell ID and beam from the synchronisation block, then MIB and SIB1: operator, TAC, cell, band, width | `nr.rs`, `polar.rs`, `ldpc.rs` | `nr -- FILE.cs8 3650 20e6` |
| UMTS (3G): scrambling codes of the cells on a carrier, then operator, LAC, RAC and cell of the strongest | `umts.rs` | `umts -- FILE.cs8 2140 20e6` |
| GSM broadcast carrier: BSIC, operator, LAC, cell, neighbours, and the messages of Cell Broadcast; GSM-R (the railways' network) the same way | `gsm.rs`, `cbs.rs` | `gsm -- FILE.cs8 952.35 2166666.6667 952.8` |
| NB-IoT: cell ID, where the carrier sits, then operator, TAC and cell | `nbiot.rs` | `nbiot -- FILE.cs8 820.6 4.56e6` |

LTE follows the path a phone takes: PSS and SSS, the PBCH, the PCFICH, the common PDCCH search space for SI-RNTI and the
PDSCH with a max-log-MAP turbo decoder. It handles 1, 2 and 4 antenna ports. When SIB1 does not fit in a capture, the
app records the carrier again, centred.

The band and the EARFCN are guessed from the frequency until SIB1 names the band. Its own field for that ends at 64,
which stands for every band above; which one, an extension says (freqBandIndicator-v9e0). Bands 87 and 88 at 420 to
427 MHz need it, as they lie over each other. Read from one real cell in band 87. Bands 31, 72 and 73, between 460 and
467.5 MHz, lie over each other too; those have been checked on synthetic cells only, 1.4, 3 and 5 MHz wide.

A TDD cell (bands 33-48) puts its SSS three symbols before the PSS instead of one, and `lte.rs` tries both. The cell
reader then skips the uplink subframes, finds the PHICH and the control region as the frame's configuration has them,
and reads DCI with TDD's extra fields. SIB1 says which of the seven configurations the cell uses. TDD has been checked on
synthetic cells only.

Every LTE cell found on a carrier is measured on its own reference signals, at the timing of its own PSS, in the central
six resource blocks of the subframes that can never be MBSFN ones (TS 36.214). Its power is the correlation of
neighbouring reference signals, which noise and the other cells do not add to; what they do add to each signal's own
power gives the SINR, and the power of the whole symbols gives the RSRQ. The receiver's gain is not known, so RSRP is
shown against the strongest cell, never in dBm. A cell too weak for its correlation to stand out of what the others
leave in it gets no values. The card also draws how the strongest cell's SINR changed over the checks (5G's SINR in
its synchronisation signals, NB-IoT's and GSM's SNR, the share of 3G's pilot in its carrier where there is no LTE). Checked on synthetic cells, with noise and
with a second cell from another site.

A cell with a warning on the air lists SIB10, 11 or 12 in SIB1's schedule, with how often they come. Then the app records
its carrier for longer, four of their rounds and at most 2 s, and `lte_warnings.rs` reads the messages in the windows
the schedule gives them, joining repeats of a transmission that one alone would not give. A long text comes in segments,
one a round, so the decoder keeps those it has for the next recording. A cell without warnings is looked at again every
quarter of an hour, one with them every two minutes. Read after TS 36.331, 36.321 and 23.041, and checked on synthetic
cells only, FDD and TDD, in noise and off a drifting clock: real warnings are rare, and a cell shows nothing between them.

5G hides its synchronisation block anywhere in the carrier, on a raster of its own, so `nr.rs` searches the raster over
the whole capture: PSS, SSS, then the PBCH with a polar decoder. The MIB says where CORESET 0 is, a DCI there says where
SIB1 is, and SIB1 goes through an LDPC decoder. The app covers a wide block (up to 100 MHz) with several captures and
records the cell once more, centred. Many carriers work only beside an LTE cell and broadcast no SIB1: of those you see
the cell ID and the band. The decoder covers the bands below 7 GHz. It has read one real cell to its SIB1, and the rest
has been checked on synthetic cells.

NB-IoT is LTE squeezed into 180 kHz, for meters, trackers and sensors. `nbiot.rs` finds it by its own synchronisation
signals (NPSS and NSSS), then reads the MIB, which takes 640 ms, and SIB1, which comes round in 2.56 s. Repetitions add
up, so a cell is read well below the noise of its channel. It has read a real carrier at the edge of an LTE one, with two
sectors of the same site on it. Carriers inside LTE and on a channel of their own have been checked on synthetic signals
only. The app looks for NB-IoT where the sweep found a narrow signal, so it does not see one inside a wide LTE carrier.
TDD carriers are not read.

UMTS puts all the cells of a network on one frequency, 3.84 million chips a second, and tells them apart by one of 512
scrambling codes. Under many calls it looks like a flat block of noise 4 MHz wide, but the pilot and the synchronisation
codes come again every 10 ms, so `umts.rs` first compares the spectrum with itself 10 ms later: where the two agree over
the width of a carrier, one is worth a search. LTE repeats itself the same way, so its carriers are left out. The
primary synchronisation code, the same in every cell, gives the slots and the frequency error, the secondary ones the
frame and the group of codes, and the pilot which code of the eight in the group it is. The strongest cell's broadcast
channel is then read from up to five paths, from one antenna or two: the master block names the operator, system
information 1 the location and routing area, and system information 3 the cell. A wide capture of 80 ms finds the cells
and mostly the operator, and the rest takes one of 1.3 s on the carrier alone. Read after TS 25.211, 25.212, 25.213 and
25.331, and checked on synthetic cells only: with noise as strong as the carrier and 6 dB stronger, a drifting clock, an
echo, a second cell 5 dB weaker, two antennas, and at the 2.4 MS/s of an RTL-SDR. No recording of a real one was at hand,
and many countries have switched 3G off. TDD, which only China used, is not read.

GSM-R is GSM on channels 940-974 (918.2-925 MHz), which the standard sets aside for railways in every country, so the
channel alone tells the two apart once a cell has been read.

Cell Broadcast is how a network writes to every phone in a cell at once: public warnings, tests of them, and the
operator's own notices. When system information type 4 says that the cell has the channel for it on the same carrier,
`gsm.rs` reads its blocks and `cbs.rs` the pages in them, in the GSM alphabet or UCS-2 (LTE carries the same pages its
own way, above). A page takes the first four of
every eight multiframes, so a 2 s capture holds a whole one about half of the time, and the app joins the pages that
several captures caught. A channel that hops over other carriers is not read. SMS goes to one phone, is encrypted and is
never touched. Cell Broadcast has been checked against the specifications (TS 23.041, 23.038, 44.012 and 45.002) and on
synthetic cells only: the one recording of GSM here is too short.

A false base station, such as the ones that send scam texts to every phone near them, uses a real operator's codes. The
Cellular page points out a cell that differs from the rest of its network in at least two ways (`odd-cells.ts`): it names
no neighbours (a GSM cell's list is empty, an LTE cell's SIB1 schedules nothing after SIB2), its area is another than that
of the two or more other cells heard, none of them names it, or it asks phones to prefer it by 80 dB or more (GSM's
cell reselect offset). Each has an innocent explanation too, a cell set up badly or the border of an area, and nobody has
published limits for them, so the app only says what differs. One that copies its surroundings well goes unnoticed. This
has been checked on made-up cells only.

Operator, area and cell together can be looked up in public databases and show where a recording was made. Please don't
put real ones in issues or tests.
