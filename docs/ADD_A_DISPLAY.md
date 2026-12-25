# Get your display supported

Omni LCD is not universal. Every display has its own USB protocol, and Omni LCD only
talks to models whose protocol is known: today 264A:233C and 264A:233D. This page
explains how to help add yours. You do not need to be a programmer for steps 1 to 3.

> [!WARNING]
> Do not send commands to a display to see what happens, and do not try the commands
> of another model. Some commands write to the display's memory and can damage it.
> Nothing in steps 1 to 3 sends anything to the display.

There is no promise that a display can be added. If its protocol cannot be learned
safely, it stays unsupported.

## The easy way

Open Omni LCD and choose **Add a display** in the menu. Pick your device, fill in what
you know, and press **Open the request on GitHub**. Your browser opens the form with
your answers; check it and send it. You need a free GitHub account. The program itself
sends nothing.

If your display is not in that list, or you prefer the command line, continue here.

## 1. Find your display

Install or unpack Omni LCD, and connect the display. Open **PowerShell** in the folder
of the program (after installation `%LOCALAPPDATA%\Programs\Omni LCD Controller`) and run:

```powershell
.\omni-lcd-cli.exe report
```

It lists devices that use a protocol of their own, for example:

```
264A:233C  HKC OVERSEAS LIMITED / 2.1 inch Round TFT LCD Display Module-B
  interface 0, usage FF06:0001, input 441 B, output 441 B, feature 0 B
  interface 1, usage FF06:0001, input 17 B, output 1025 B, feature 0 B
```

Not sure which one is the display? Shut the computer down, disconnect the display's
USB cable, start again and repeat the command. The entry that disappeared is the
display. Do not disconnect the pump or its power cable.

If it says `in the device list`, the display is already known; the word after the name
tells whether it is supported.

Then create a data entry for it, with its ID from the list:

```powershell
.\omni-lcd-cli.exe report --entry 264A:233C
```

The USB data is filled in. Complete what you know: name, brand, category, screen size
and shape, brightness, official program. **Leave `null` where you are not sure**; a
missing value is better than a wrong one. The [device list](../devices/README.md)
explains the fields.

## 2. If it is not in the list

Some displays are not HID devices. This command lists all connected USB devices,
without serial numbers. It only reads:

```powershell
Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'USB\VID_*' | Select-Object Class, FriendlyName, @{ n = 'Id'; e = { ($_.InstanceId -split '\\')[1] } } | Sort-Object Id -Unique | Format-Table -AutoSize
```

A display that is connected with HDMI or DisplayPort is a normal monitor and does not
need Omni LCD.

## 3. Send a request

Open an issue on GitHub and choose **Request a display**. It asks for:

| What | Example |
| --- | --- |
| Product and exact model | cooler or case name, link to the product page |
| USB ID | `264A:233C` |
| The data entry | output of `report --entry`, completed as far as you can |
| Resolution and shape | 480x480, round |
| Official program and its version | TT RGB PLUS, version from its About page |
| What the official program can do | pictures, GIF, brightness, rotation |
| Known open-source projects for it | link |
| Whether you can test new versions | yes / no |

Look through the text before you send it: issues can be read by others. Do not include
serial numbers, and do not attach the official program, its files or its firmware.

## 4. Record the USB traffic (advanced, only when asked)

Often the protocol is not documented anywhere. Then a recording of what the official
program sends is needed. If you are not comfortable with this, skip it; someone else
with the same display may do it.

It needs [Wireshark](https://www.wireshark.org) with its optional component USBPcap.
USBPcap installs a **system driver** and needs a restart. You can uninstall both
afterwards.

> [!CAUTION]
> A recording can contain everything that goes through the same USB controller,
> **including the keys you type**. Record only the display, type nothing meanwhile,
> and send only the filtered file as described below.

1. Close the official program. Prepare a completely red picture in the exact size of
   the display.
2. In Wireshark, open the settings of the USBPcap interface that lists your display.
   Turn off capturing from all devices, and select only the display.
3. Make one short recording, about 10 seconds, for each of these:
   1. starting the official program;
   2. showing the red picture;
   3. showing a short GIF;
   4. changing the brightness, first to 100%, then to 50%.
4. **Never record a firmware update**, and do not start one for this.
5. Click a packet of the display and read its device address, for example `1.7.2`: the
   middle number is the device. Enter the filter `usb.device_address == 7`, then use
   *File, Export Specified Packets* with *Displayed* selected.
6. Open the exported file again and check that it contains only the display.
7. Name the files after what you did, for example `red-picture.pcapng`, and note the
   official program's version. The recordings can contain the display's serial number.
   Ask in the issue before you attach them if you do not want to publish that.

## What happens next

1. The recording is compared with known protocols. New code is only written for
   commands that are understood; memory, firmware, pump and fan commands are left out.
2. You get a test version and run it on your display. It starts with one still picture.
3. When pictures, speed and reconnection work, the model is listed as supported.

## For developers

- [The protocol notes](research/thermaltake-lcd-protocol.md) show what is needed: USB
  layout, packets, replies, timing, and which commands are unsafe.
- A display is a type that implements `DisplayDriver` in `src/devices/mod.rs`. The
  driver for the current displays is in `src/devices/thermaltake`. Search for new
  devices is in `src/devices/discovery.rs` and only covers Thermaltake at the moment.
- Do not copy code from GPL projects; Omni LCD uses the MIT license. Facts about a
  protocol can be used; name the source.
- `omni-lcd-cli` has `test-pattern` and `benchmark` for checking a new driver.
