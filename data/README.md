# Reverse engineering

## Sniff a USB port

> Captured on Razer Blade 16 2023

Use [WireShark to capture USB packets](https://wiki.wireshark.org/CaptureSetup/USB#Windows).
To filter razer only packets I used filter `frame.len == 126`.

Also disable all keyboard lightning, it generates a lot of traffic.

An example of single packet: `144 50.302891 host 1.1.0 USBHID 126 001c000000040d0201010000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000b00 SET_REPORT Request`

The sniffing process begins with start capture in WireShark, then do actions in Razer Synapse and annotate which action corresponds to which USB packet.

## Process the Data

I dumped some examples

* [wireshark_dump_raw.csv](wireshark_dump_raw.csv) - example data capture from wireshark
* [annotations.csv](annotations.csv) - annotations of actions
* [extract_data_from_capture.py](extract_data_from_capture.py) - script filters out the data and keeps only annotated one

A lot of time is saved thanks to [protocol decoding](https://github.com/openrazer/openrazer/wiki/Reverse-Engineering-USB-Protocol#phase-4---decoding-the-protocol) from [openrazer](https://github.com/openrazer/openrazer).

After running the script, we get the table, that says which command correspods to which action. As you can see, commands have variable number of arguments.

| action                                | cmd   |   argc | arg0   |   arg1 | arg2   |   arg3 |
|---------------------------------------|-------|--------|--------|--------|--------|--------|
| set balanced auto fan mode            | 0d02  |      4 | 01     |     01 | 00     |     00 |
|                                       | 0d02  |      4 | 01     |     02 | 00     |     00 |
| set balanced manual fan mode 3500 rpm | 0d02  |      4 | 01     |     01 | 00     |     01 |
|                                       | 0d02  |      4 | 01     |     02 | 00     |     01 |
|                                       | 0d01  |      3 | 01     |     01 | 23     |        |
|                                       | 0d01  |      3 | 01     |     02 | 23     |        |
| set balanced manual fan mode 2000 rpm | 0d01  |      3 | 01     |     01 | 14     |        |
|                                       | 0d01  |      3 | 01     |     02 | 14     |        |
| set balanced manual fan mode 5000 rpm | 0d01  |      3 | 01     |     01 | 32     |        |
|                                       | 0d01  |      3 | 01     |     02 | 32     |        |
| set balanced auto fan mode            | 0d02  |      4 | 01     |     01 | 00     |     00 |
|                                       | 0d02  |      4 | 01     |     02 | 00     |     00 |
| set silent mode                       | 0d02  |      4 | 01     |     01 | 05     |     00 |
|                                       | 0d02  |      4 | 01     |     02 | 05     |     00 |
| set custom mode, cpu boost, gpu high  | 0d02  |      4 | 01     |     01 | 04     |     00 |
|                                       | 0d02  |      4 | 01     |     02 | 04     |     00 |
|                                       | 0d07  |      3 | 01     |     01 | 03     |        |
|                                       | 0d07  |      3 | 01     |     02 | 02     |        |
| custom mode, cpu high, gpu high       | 0d07  |      3 | 01     |     01 | 02     |        |
| custom mode, cpu middle, gpu high     | 0d07  |      3 | 01     |     01 | 01     |        |
| custom mode, cpu low, gpu high        | 0d07  |      3 | 01     |     01 | 00     |        |
| custom mode, cpu low, gpu middle      | 0d07  |      3 | 01     |     02 | 01     |        |
| custom mode, cpu low, gpu low         | 0d07  |      3 | 01     |     02 | 00     |        |
| custom mode, cpu low, gpu high        | 0d07  |      3 | 01     |     02 | 02     |        |
| custom mode, cpu boost, gpu high      | 0d07  |      3 | 01     |     01 | 03     |        |
| enable max fan speed                  | 070f  |      1 | 02     |        |        |        |
| disable max fan speed                 | 070f  |      1 | 00     |        |        |        |
| custom mode, cpu overclock, gpu high  | 0d07  |      3 | 01     |     01 | 04     |        |
| custom mode, cpu boost, gpu high      | 0d07  |      3 | 01     |     01 | 03     |        |
| battery health, 80%                   | 0712  |      1 | d0     |        |        |        |
| disable battery health                | 0712  |      1 | 50     |        |        |        |
| enable battery health                 | 0712  |      1 | d0     |        |        |        |
| decrease keyboard light               | 0303  |      3 | 01     |     05 | 00     |        |
|                                       | 0303  |      3 | 01     |     05 | 00     |        |
| increase keyboard light               | 0303  |      3 | 01     |     05 | 0f     |        |
| set lid logo static                   | 0302  |      3 | 00     |     04 | 00     |        |
|                                       | 0300  |      3 | 00     |     04 | 01     |        |
| set lid logo breathing                | 0302  |      3 | 00     |     04 | 02     |        |
|                                       | 0300  |      3 | 00     |     04 | 01     |        |
| set lid logo off                      | 0302  |      3 | 00     |     04 | 00     |        |
|                                       | 0300  |      3 | 00     |     04 | 00     |        |

## Software-Controlled Features (No EC / USB HID Command)

USB captures on the Razer Blade 14" (2025) (`RZ09-0530`, PID `0x02c5`) confirmed that several Synapse features have **no dedicated EC/HID command** and are instead implemented purely in software (or handled by standard OS interfaces):

- **Display Refresh Rate (60/120Hz) & Auto-60Hz on Battery**: Switching refresh rate sends zero USB HID packets — Synapse uses the OS display API (`ChangeDisplaySettingsEx` / `SetDisplayConfig` on Windows). Auto-switching to 60Hz on battery is handled by Synapse's background service listening to OS power-source events.
- **Automatic Plugged-In ↔ On-Battery Performance Profile Switching**: The EC does not automatically switch `0x0d02` modes when plugging or unplugging power; it simply retains the last mode byte written. Synapse's background service watches power events (and queries `0x078c` for power source) and sends `0x0d02` in software.
- **Manual Fan Curves**: The EC does not store a temperature-to-RPM fan curve. Synapse puts the EC into Manual fan mode (`0x0d02` with `fan_mode = 0x01`) and runs a ~1 Hz software loop that evaluates CPU/GPU temperatures and sends independent per-zone target RPMs via `0x0d01` (`[0x01, 0x01, cpu_rpm/100]` and `[0x01, 0x02, gpu_rpm/100]`).
- **Gaming Mode (Win / Copilot / Alt+Tab / Alt+F4 Disable)**: Sends zero USB HID packets to the EC. Synapse implements key suppression entirely in software via its Windows keyboard filter driver / low-level hook.
- **Windows Dynamic Lighting Handoff**: No EC handoff command is sent. Supported Blade models expose a standard hardware USB HID LampArray interface (Usage Page `0x0059`, Usage `0x0001`, e.g., `MI_03` on Blade 14" 2025), which Windows Dynamic Lighting controls natively whenever Synapse is not running or overriding it.
- **Keyboard Brightness Hotkeys**: Pressing `Fn + brightness up/down` is handled directly by EC firmware without host software; `0x0303` (`SET_KBD_BRIGHTNESS`) is only needed when setting or syncing brightness from the OS.
