# Setting up a radio

On macOS a radio works as soon as you plug it in. Linux needs one file and Windows, for an RTL-SDR, a driver. Everywhere
the browser has to be Chrome, Edge or another Chromium, and no other program may use the radio at the same time.

**Nobody has reported yet how this goes on Linux and Windows.** The steps below come from the makers of the radios and
of the browser, and were not tried with SDRetriever. If you follow them, please [say how it
went](https://github.com/mszula/sdretriever/issues), also when all is well.

## Linux

The browser may open a USB device only when the system lets your user do it. That takes a udev rule. This one covers
every radio SDRetriever knows:

```bash
sudo tee /etc/udev/rules.d/60-sdretriever.rules >/dev/null <<'RULES'
# HackRF One and Pro, Jawbreaker, rad1o
SUBSYSTEM=="usb", ATTR{idVendor}=="1d50", ATTR{idProduct}=="6089", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="1d50", ATTR{idProduct}=="604b", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="1d50", ATTR{idProduct}=="cc15", MODE="0660", TAG+="uaccess"
# RTL-SDR
SUBSYSTEM=="usb", ATTR{idVendor}=="0bda", ATTR{idProduct}=="2832", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="0bda", ATTR{idProduct}=="2838", MODE="0660", TAG+="uaccess"
# Airspy R2 and Mini, HydraSDR RFOne
SUBSYSTEM=="usb", ATTR{idVendor}=="1d50", ATTR{idProduct}=="60a1", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="38af", ATTR{idProduct}=="0001", MODE="0660", TAG+="uaccess"
# Airspy HF+
SUBSYSTEM=="usb", ATTR{idVendor}=="03eb", ATTR{idProduct}=="800c", MODE="0660", TAG+="uaccess"
RULES
```

```bash
sudo udevadm control --reload-rules
```

Then unplug the radio and plug it in again. `uaccess` gives it to whoever sits at the computer. If you work over a
remote desktop, or your system has no systemd, use `GROUP="plugdev"` in its place and add your user to that group. If
you have installed `rtl-sdr`, `hackrf` or `airspy` from your distribution, their rules may be there already.

### An RTL-SDR that is "in use by another tab or program"

It was made to receive television, so Linux loads a television driver for it, and Chrome doesn't take a device away from
that one. Unload it:

```bash
sudo rmmod dvb_usb_rtl28xxu
```

To keep it from coming back:

```bash
echo 'blacklist dvb_usb_rtl28xxu' | sudo tee /etc/modprobe.d/blacklist-rtl-sdr.conf
```

### Chromium from Snap

Ubuntu's Chromium is a snap, and those get USB devices only when you connect them:

```bash
sudo snap connect chromium:raw-usb
```

## Windows

A browser reaches a USB device only through Microsoft's driver WinUSB. HackRF, Airspy and HydraSDR tell Windows to use
it, so they should work when plugged in. An RTL-SDR may get a television driver instead, or none, and
[Zadig](https://zadig.akeo.ie) gives it WinUSB:

1. Plug in the RTL-SDR and start Zadig.
2. In Options, turn on "List All Devices".
3. Pick "Bulk-In, Interface (Interface 0)" from the list. It may also be called RTL2832U, RTL2832UHIDIR or Blog V4. The
   USB ID below has to be `0BDA 2838` or `0BDA 2832`. **Check it before you go on**: with another device picked, you
   would replace the driver of that one, a keyboard's for example.
4. The box to the right of the arrow should say WinUSB. Press "Replace Driver".
5. Unplug the RTL-SDR, plug it in again and connect it in SDRetriever.

In another USB port Windows may see it as a new device, and then you do this once more. Television programs stop seeing
the stick; to give it back to them, uninstall the device in Device Manager together with its driver.

[rtl-sdr.com](https://www.rtl-sdr.com/rtl-sdr-quick-start-guide/) has the same with pictures.

## Short waves

An RTL-SDR, an Airspy R2 or Mini and a HydraSDR start at about 24 MHz. Some get short waves another way, and Settings,
under "Short waves", is where you say so:

- **RTL-SDR Blog V4** has them by itself, with nothing to set.
- **RTL-SDR Blog V3** can sample its antenna without the tuner, from 0.5 to 14.4 MHz. There is no gain to set there.
  Nothing tells a V3 from other sticks, so the app can't know that it is one.
- **A converter** between the antenna and the radio moves everything up by 100, 120 or 125 MHz. While it is set, the
  radio is swept from 1 to 60 MHz only, as nothing else gets through.

Short waves also need another antenna: a long wire or a loop.

Nobody has tried a V3 or a converter with SDRetriever yet, only made-up ones in tests.

## Still not working

- In the browser's list of radios there is none: try another cable, as many carry only power, and another port.
- A HackRF with a PortaPack that shows its own menu isn't a radio to the computer. Close the browser's list, and the app
  offers to switch it.
- An RTL-SDR that was cut off in the middle of its work may hang until you unplug it.
- `chrome://device-log` shows what the browser says about the device.

If none of this helps, [open an issue](https://github.com/mszula/sdretriever/issues/new/choose) with the radio, the
system, the browser and what the app says next to the radio.
