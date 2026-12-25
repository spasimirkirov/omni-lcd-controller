# Device list

`devices.json` lists the displays known to Omni LCD with their technical data.
`devices.schema.json` describes the format; editors such as VS Code use it to check
the file while you type.

The list is information only. An entry with the status `requested` or `known` never
makes Omni LCD send anything to that display: this needs a driver. A test compares all
`supported` entries with the drivers.

| Display | USB ID | Category | Screen | Status |
| --- | --- | --- | --- | --- |
| Thermaltake 2.1" round LCD | 264A:233C | CPU Cooler | 480x480, circle | supported |
| Thermaltake 3.9" LCD panel | 264A:233D | External Display | 480x128, rectangle | supported |

## Add a display

Follow [the guide](../docs/ADD_A_DISPLAY.md). `omni-lcd-cli.exe report --entry VID:PID`
writes most of the entry. Then either paste it into the *Request a display* issue, or
add it to `devices.json` and open a pull request. Do not include serial numbers.

## Fields

`null` means unknown. Please do not guess.

| Field | Meaning |
| --- | --- |
| `id` | brand and product ID, for example `thermaltake-233c` |
| `category` | `cpu_cooler`, `external_display`, `case_display` or `other` |
| `status` | `supported`: works. `known`: protocol understood, no driver. `requested`: only described |
| `usb` | IDs and names as the device reports them |
| `screen` | size in pixels as the display is built, shape and diagonal |
| `interfaces` | HID interfaces; lengths in bytes as Windows gives them, including the report ID. `role`: `control` or `frames` |
| `features` | whether the display can change its brightness and report the coolant temperature |
| `picture` | format it accepts, chroma of JPEG, and the largest picture Omni LCD sends |
| `measured_fps` | pictures per second the display answered, not values from advertising |
| `official_software` | program of the manufacturer |
| `protocol` | file or link that documents the protocol |
| `notes` | anything else worth knowing |
