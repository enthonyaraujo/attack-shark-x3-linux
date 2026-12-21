# Reverse Engineering Report: ATTACK SHARK X3 SOFT.exe

## 1. Executable Identity & Packaging Analysis

- **Target File**: `ATTACK SHARK X3 SOFT.exe`
- **File Format**: PE32 executable for MS Windows (GUI), Intel i386 (32-bit), 10 sections.
- **Packer / Wrapper**: Inno Setup Setup Data (v6.1.0) (Unicode).
  - Overlay size: ~2.7 MB starting at byte offset `1,232,384`.
  - Compression: `zlb\x1a` stream containing the installed application payloads.
- **Extracted Application Core**:
  - `X3.exe` (631 KiB, PE32 GUI executable, build date Jan 2024 / Nov 2025).
  - `hiddriver_1.dll` (79.5 KiB) — USB HID communication wrapper for 2.4 GHz wireless receiver.
  - `hiddriver_2.dll` (79.5 KiB) — USB HID communication wrapper for wired USB connection.
  - `hidapi.dll` (82.5 KiB) — Official Signal 11 / libusb HIDAPI library.
  - `DuiLib.dll` (1.12 MiB) — DirectUI library for C++ (GUI framework).
  - `Hook.dll` (160 KiB) — Low-level keyboard/mouse hook for recording macro sequences.
  - `res/` — DirectUI XML layouts (`main.xml`, `MS/MS_1/ms_1_page.xml`, `lan.xml`) and complete PNG skins.

## 2. Architecture & Frameworks

- **GUI Framework**: DuiLib (DirectUI Lib, open-source C++ UI library using XML layout definitions and PNG skins).
- **Communication Layer**:
  - `hiddriver_1.dll` and `hiddriver_2.dll` export:
    - `Set_VIDPID(vid, pid)`
    - `Open_FeatureDevice()`
    - `Close_FeatureDevice()`
    - `SetFeature(report_buffer, length)`
    - `GetFeature(report_buffer, length)`
    - `Hid_Read()`, `Hid_Write()`
    - `Open_DevMonitor()`, `Close_DevMonitor()`
  - Uses Windows `HidD_SetFeature` to send configuration reports.
- **Local Persistence**:
  - Windows stores profiles in `%APPDATA%\Attack SharkX3Mouse\ms_1\pro.data`.
  - Windows stores macros in `%APPDATA%\Attack SharkX3Mouse\ms_1\macro.data`.
  - The tested X3 returned configuration data over USB and 2.4 GHz after a [0xA0 request and readiness check](usb-protocol.md#6-settings-readback). A direct GET alone was insufficient. Named profiles and macro sequences stay local.

### X3 macro encoding

In the extracted `X3.exe`, the playback controls at `0x416CF0–0x416D29` select
mode 0, 1 or 2. The count check at `0x416DBB–0x416DEA` accepts 1–255.
The serializer at `0x41438E` and `0x4143BD` places mode at offset 0 and
count at offset 4. The event encoder at `0x414400–0x4144DC` converts
milliseconds to 10 ms ticks and marks releases with bit 7.

The assignment path at `0x413F0E` precedes macro upload at `0x413F4C`.
The wired and wireless page writers at `0x413625–0x4136BD` and
`0x41377C–0x413865` use different pacing and final lengths. These are
static observations from this installer build. The [hardware checks](usb-protocol.md#7-hardware-verification)
also confirmed playback over both wired USB and the 2.4 GHz receiver on the tested X3.

The insertion handler at `0x40C980` assigns `F1`, `F2`, `F3`, `F5` and `F4`
to left, right, middle, forward and back respectively. At `0x4144C9`,
Windows ORs the tick count with `01` or `81`. Linux now matches this
encoding within the supported 10–1270 ms range. The separate Windows
path for longer delays remains outside the supported range.

On the FA60, a fixed single run of Shift followed by Forward on button 4
produced extra sequences with bytes `04 87 0A 85` for the delays. A control
using only Shift keys also produced extra sequences. Using `05 87 0B 85`
instead, one reported click produced one complete sequence and three clicks
produced three. The observed intervals were about 48, 67 and 105–106 ms.
The fourth interval follows the final release and cannot be measured from
these events. The receiver exposes no independent physical trigger count.

### X3 button menu

The addresses here refer to the extracted `X3.exe` with SHA-256
`db7e366f06aa6b06e73cd3a76c7c4d02cf8927e0d9b80d6a838a179d4c52ab41`.
The menu in `res/MS/MS_1/ms_1_menu.xml` contains 49 leaf entries after
excluding explicitly hidden items. Labels come from `res/lan.xml`.
Two entries open the shortcut and macro editors. For the other 47,
the identifiers at `0x412590–0x4129CC` map to three-byte actions through
the lookup at `0x4146A0` and the table at `0x41C4A8` (stride `0x14`).

All 47 presets in [the Linux selector](../src/buttons/mod.rs) match the
table. For example, Browser Favorites sends Ctrl+Shift+O, Screen Capture
sends Shift+Win+S and Easy Aim (ID `16` hex) sends `10 00 03`. Older
Linux profiles with `10 00 00` keep that value. This comparison covers
menu entries and encoded actions. The running firmware, desktop and active
application determine the actual effects.

### X3 file exchange

The file picker filters identify `.pro` and `.macro` as exchange formats.
`pro.data` and `macro.data` are internal application stores. The
[experimental converter](../src/config/exchange/windows.rs) interprets
little-endian integers and null-terminated UTF-16LE names in fixed records.

| Record | Evidence in X3.exe | Fields used by Linux |
| --- | --- | --- |
| Macro, 240 bytes | Write at `0x40C7A5`, read at `0x40C34E`, copy at `0x414CFF` | Name in 24 code units including the terminator, 32-bit repeat and event counts at `0x30` and `0x34`, up to 46 events at `0x38`. Playback mode belongs to the profile. |
| Profile, 32,992 bytes | Write at `0x410318`, read at `0x414935`, defaults at `0x4155E0` | Name in 100 code units including the terminator, six stages, 18 button records starting at `0x9A0` with stride `0x4F8`. |
| Sensor | `0x414016–0x414277` | DPI in units of 50 at `0x8C4`, stage enable flags at `0x904`, zero-based active stage at `0x934`, colors at `0x960`. |
| Power and polling | `0x413DB1`, `0x41000B`, `0x413EBA` | Deep sleep in minutes at `0x92C`, sleep in half-minutes at `0x930`, polling index at `0x938`, debounce in units of 2 ms at `0x958`. |
| Button | `0x412EE2–0x412F23`, `0x414CEB`, `0x414340` | Menu ID at +1, custom key and modifiers at +3 and +7. Macro mode at +`0x0C`, name at +`0x10`, repeat count at +`0x40`, 16-bit event count at +`0x44`, events at +`0x440`. |

An event occupies four bytes. The first two encode usage and action
(1 for press, 2 for release). The last two store the delay in milliseconds.
Linux transfers only modeled fields and initializes the remaining bytes
on export. Keep original files. Tests check local fixtures, round trips
and malformed records.

On 2026-12-21, the original X3.exe on Windows 11 imported a Linux profile
named `Fedora X3 06` with the wired FA61 attached. The panel showed 800 DPI
active, 1000 DPI in stage two and Backward on button 5. The name persisted
after closing the program. Its export matched the Linux file in all 32,992
bytes. The Linux app also imported and re-exported the Windows default
profile unchanged. Neither profile contained a bound macro.

A separate 240-byte macro also survived the Linux → Windows → Linux exchange
unchanged. Its last delay was 50 ms in both files, although the Windows
editor showed 10 ms. File equality does not verify playback timing or the
handling of embedded macros by X3.exe.

## 3. Discovered Hardware Targets

- **Vendor ID**: `0x1D57` (Beken / Xenta)
- **Product ID 2.4G Wireless**: `0xFA60`
- **Product ID Wired USB**: `0xFA61`
- **USB HID Interfaces**:
  - `MI_00`: Boot keyboard
  - `MI_01`: Standard mouse input
  - `MI_02`: Composite control (Consumer control, Usage Page `0x000A` Battery input reports, Usage Page `0x000B` Configuration feature reports)
  - `MI_03`: Extended keyboard input
