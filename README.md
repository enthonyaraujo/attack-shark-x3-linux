# Attack Shark X3 — Native Linux Driver & GUI

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
[![Rust](https://img.shields.io/badge/Rust-1.90+-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Linux%20(Wayland%20%2F%20X11)-blue.svg)]()

A native, independent, and open-source **Rust** implementation for configuring the **Attack Shark X3** mouse on Linux, without relying on Wine or proprietary Windows software.


![preview](docs/preview.png)

---

## Features

- **DPI Configuration**:
  - DPI stages adjustment (50 to 26,000 DPI in steps of 50).
  - Click the color swatch to edit a stage's RGB indicator. Use the checkbox to include it in DPI cycling and the dot to select it. Select another enabled stage before disabling the current one.
  - Finish with **Save DPI** on a local profile or **Apply DPI** in the live mouse view.
- **Performance and Sensor (PixArt PAW3395)**:
  - Polling rate: 125 Hz, 250 Hz, 500 Hz, and 1000 Hz.
    Applying settings over 2.4 GHz takes about 2.5 seconds to allow the receiver
    to process the configuration reports; mouse input keeps its selected rate.
  - Lift-Off Distance (LOD): 1 mm and 2 mm.
  - Button response time (Debounce): 2 to 50 ms.
  - Ripple Control (On/Off).
  - Angle Snapping (On/Off).
  - Motion Sync (On/Off).
- **Power Management**:
  - Sleep time: 0.5 to 30 minutes.
  - Deep sleep time: 1 to 60 minutes.
  - Wireless battery level in 10% steps and sleep status via HID.
- **Button Remapping**:
  - Individual configuration of the 5 physical buttons (Left Click, Right Click, Middle Click, Forward, and Back).
  - The [49 menu options](docs/reverse-engineering.md#x3-button-menu) include 47 presets, a custom shortcut editor and macro assignment. Media, browser and application shortcuts depend on the desktop and active application. The Windows key maps to Super on Linux.
- **Hardware Macros**:
  - In **Macro Manager**, select a button and choose **Fixed count** (1–255 runs), **Until a key is pressed**, or **While held**.
  - Record or insert keyboard and mouse actions. Use **Assign & Upload** to send up to 50 events (25 press/release pairs). Keep at least one left-click button.
  - New macros default to one run. Existing macros saved with `slot = 2` retain **While held**.
- **Profiles and Persistence**:
  - Experimental **Mouse settings** view for compatible X3 mice on wired USB and 2.4 GHz. The app reads DPI, sensor options, power, polling rate and button assignments on connection.
  - Select **Copy** in this view to save a separate local copy. Selecting, renaming, adding, deleting or resetting a saved profile only changes local data. Macro sequences remain local until uploaded.
  - Automatic persistence in `~/.config/attack-shark-x3/config.toml`.
- **Native Graphical Interface**:
  - Built with `egui/eframe`, using X11 or XWayland in Wayland sessions (GNOME, KDE Plasma, XFCE, etc.).
  - **Mouse Attribute** opens system mouse settings on GNOME, KDE Plasma, Xfce, Cinnamon and MATE when the desktop's settings utility is installed.

---

## Protecting saved settings

The app checks every saved profile and macro before loading or saving
`config.toml`. Changes are saved through a temporary file in the same directory.
If another window changes the file, reopen the app to load those changes.

**Local settings protected** means the file could not be read or validated.
The app leaves it untouched and blocks edits and mouse writes. Close the app,
make a backup, then correct the reported problem or move the file aside to
start with defaults. Older versions could reuse IDs after adding macros or
deleting profiles. Give each duplicate a distinct `id` within its list,
keeping the names and sequences. An empty sequence is a draft and cannot
be uploaded.

## Editing and recording macros

![Macro Manager with a two-event sequence](docs/macro-manager.png)

In **Macro Manager**, choose **+ Add** for an empty sequence. Select **Record**,
keep the window focused and type the keys you want to record. Click inside
the recording pad to include mouse buttons. Release the keys, then choose
**Stop recording** to append the events. Esc, Cancel or loss of focus discards
the unfinished recording. The editor only receives input delivered to its
window. Insert modifiers manually if the desktop intercepts a shortcut or
you need a specific left or right modifier.

Choose recorded timing, the default delay or the 10 ms minimum before recording.
Delays follow each event and use 10 ms steps from 10 to 1270 ms. Recording
rounds and limits intervals to that range. The final event follows the default
when recording delays. Edit any delay in the list or choose **Use default for
all**. Select a row to move an event, insert another pair, replace a key or
delete its pair. The editor rejects changes that would leave a key held down.

Uploads follow the Windows X3 encoder. When an interval changes, the row
shows the value sent to the mouse. For example, a 40 ms delay is sent as
50 ms and 70 ms stays at 70 ms. Files retain the entered values. Actual
playback times depend on the mouse and connection.

## Importing and exporting

Use **Import profile** or **Export profile** under **Profile**. Use **Import
macro** or **Export macro** in **Macro Manager** for a single sequence.
Choose a file or enter a full path. An import selects a new local copy.
It leaves existing entries and the mouse untouched. Export requires a new
filename. Review imported assignments and sequences before applying them.

| Format | Contents and limits |
| --- | --- |
| `.toml` | Recommended for Linux transfers. One profile with its assigned sequences or one macro with all editor settings. The application's full `config.toml` is a separate format. |
| `.pro` | Experimental Windows X3 profile with six DPI stages, even debounce values, supported actions and up to 46 events per assigned macro. |
| `.macro` | Experimental Windows X3 sequence with up to 46 events. Standalone files use fixed count. Use a profile or TOML to keep continuous playback modes. |

With the X3 connected by USB, the [tested Windows build](docs/reverse-engineering.md#x3-file-exchange)
imported and re-exported a Linux profile with factory buttons and a separate
macro file. Both files came back byte-for-byte identical. Profiles with
embedded macros still need testing in the Windows app.
Keep originals and backups. Internal Windows `.data`
files are unsupported. Only supported settings are transferred. Delays that
cannot be represented exactly are rejected. A profile with an unknown button
code or missing macro sequence must be completed before export.

## Keeping different macros in each profile

Select a local profile, open **Macro Manager**, choose a sequence and a button,
then select **Save to profile**. This stores a copy on your computer without
writing to the mouse. Editing or deleting the library entry leaves that copy
intact. To edit a saved sequence, select its button and choose **Copy from
profile**. This adds a separate library entry. Save it to the same button
again to update the profile.

The X3 shares each button's macro storage across profiles. **Apply profile…**
restores the sequences saved in the selected profile. **Assign & Upload** from
a local profile updates the selected button and restores the other assigned
sequences. Review the list before confirming. Hover over a sequence to see its
key presses and releases.

Older profiles and copies read from the mouse may contain only a button's
macro slot. For each missing sequence, use **Save to profile** or choose a
different button action before applying the profile. If an upload stops,
the mouse may have an incomplete sequence. Check the assignments and explicitly
reapply the intended profile before using those buttons.

## Checking mouse settings

Connect the X3 with a USB data cable or wake it on the 2.4 GHz receiver.
If both are present, the app uses the cable. A successful read shows
**Mouse settings · USB** or **Mouse settings · 2.4 GHz** without changing
your saved profiles.
In this view, changing the polling rate or a button sends the updated settings
using the values read from the mouse. DPI edits wait for **Apply DPI**. Resetting
the mouse requires confirmation.

**Local profile** appears after a failed read, when you select a
saved profile or when `auto_connect = false`. Edits stay on this computer.
If a read fails, check the cable or wake the wireless mouse, then choose
**Read mouse**.
A timeout alone does not mean the mouse is asleep. The app shows **Device
Sleep!** only when the receiver reports sleep and can retry a failed read
when the mouse wakes.

To replace the mouse settings with a saved profile, save any DPI edits with
**Save DPI**, choose **Apply profile…**, review the values and select
**Replace settings**. This replaces the full configuration, including button
assignments. **Assign & Upload** from a local profile also asks before replacing
the entire button table and uploading its macros. In the live **Mouse settings**
view, this action uploads only the selected sequence. Cancel a confirmation or
press Esc to leave the mouse unchanged.

With automatic readback enabled, the app checks the settings after sending
them. Keep the mouse active until verification finishes. If the values differ,
the live view shows what the X3 returned. A failed check leaves edits
local. The app never resends changes to resolve a mismatch. For macros, it
can verify the button assignment only. Test the sequence separately.

To check the active connection from a source checkout, close the GUI and run

```sh
cargo run --locked -- --diagnose-readback
```

This sends only read requests. It does not apply settings or save a profile.
See [readback and validation](docs/usb-protocol.md#6-settings-readback)
for the supported layout and the hardware test procedure.

## Installation and Execution

Use a package built for your CPU architecture. Native packages install the menu
entry, icon, runtime dependencies and mouse permissions automatically:

- **Debian / Ubuntu:** open the `.deb` in the system package installer, or run
  `sudo apt install ./attack-shark-x3_1.0.5_amd64.deb`.
- **Fedora:** open the `.rpm` in the system package installer, or run
  `sudo dnf install ./attack-shark-x3-1.0.5-1.x86_64.rpm`.
- **Arch:** install the generated `.pkg.tar.zst` with `sudo pacman -U ./attack-shark-x3-*.pkg.tar.zst`.
- **AppImage:** allow the file to run as a program and launch it. Required application
  libraries are bundled. If mouse access is missing, the app opens the system
  authentication dialog and configures access automatically. The GUI runs as your
  normal user; only the permission helper requests administrator access.

The title bar follows your desktop's window manager. Closing the window hides it
in a working system tray; the tray can restore it or quit the application.
On desktops without a tray host, closing exits normally. GNOME's availability of
tray icons depends on the desktop session; the app does not install or enable
Shell extensions.

Portable builds target **glibc 2.35 or newer** on standard Linux desktops with
X11/XWayland, udev/logind and a graphics driver. See
[compatibility](docs/compatibility.md) for scope and validation limits. This is
not a claim of support for every Linux version or libc implementation.

### Building from source

For development, use Rust **1.90+** and the udev development headers (HIDAPI is compiled into the binary):

```bash
# Fedora
sudo dnf install gcc pkgconf-pkg-config systemd-devel
# Debian / Ubuntu
sudo apt install build-essential pkg-config libudev-dev
# Arch
sudo pacman -S base-devel rust systemd

cargo build --release --locked
./target/release/attack-shark-x3
```

A source checkout can install permissions using `bash scripts/install-udev.sh`.
This developer step is already handled by the distributed native packages and
the AppImage's first-run setup.

For package builders, ABI baseline checks and automated installation tests, see
[packaging](docs/packaging.md).

---

## Project Structure

```text
attacksharkx3-linux/
├── Cargo.toml
├── README.md
├── LICENSE
├── assets/                  # Original visual assets and icons
├── docs/
│   ├── reverse-engineering.md  # Detailed reverse engineering report
│   ├── usb-protocol.md         # Complete HID protocol specification
│   └── compatibility.md        # Compatibility with distros and environments
├── packaging/
│   ├── udev/                   # Udev rules (70-attack-shark-x3.rules)
│   ├── desktop/                # .desktop shortcut for system menu
│   ├── deb/                    # Script to generate .deb package
│   ├── rpm/                    # Spec file to generate .rpm package
│   └── appimage/               # Script to generate AppImage
├── scripts/
│   └── install-udev.sh         # Helper script for installing permissions
├── src/
│   ├── main.rs                 # Executable entry point
│   ├── lib.rs                  # Reusable Rust library
│   ├── app.rs                  # Main eframe application loop
│   ├── protocol/               # Encoding and decoding of HID packets
│   │   ├── constants.rs
│   │   ├── checksum.rs         # 16-bit big-endian checksum calculation
│   │   ├── sensor.rs           # Report 0x04 (DPI, LOD, sensor)
│   │   ├── power.rs            # Report 0x05 (Sleep and debounce timers)
│   │   ├── polling.rs          # Report 0x06 (Polling rate)
│   │   ├── buttons.rs          # Report 0x08 (18-slot mapping)
│   │   ├── macro_upload.rs     # Report 0x09 (Macro block upload)
│   │   └── battery.rs          # Report 0x03 (Battery/sleep status)
│   ├── device/                 # HID detection and communication via hidapi
│   ├── dpi/                    # Business rules and DPI validation
│   ├── buttons/                # Button actions and remapping
│   ├── macros/                 # Macro manager
│   ├── profiles/               # Profile manager
│   ├── config/                 # TOML persistence
│   └── gui/                    # egui/eframe visual components
└── tests/
    └── protocol_tests.rs       # Automated protocol and checksum tests
```

---

## Automated Tests

The project includes unit and integration tests that validate every byte of the constructed packets against real captures from the reference software:

```bash
cargo test
```

---

## License

Distributed under the [MIT](LICENSE) license.
