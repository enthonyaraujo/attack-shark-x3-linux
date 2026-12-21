# USB / HID Communication Protocol — Attack Shark X3

## 1. Framing and Report IDs

Communication is handled via **HID Feature Reports** on Usage Page `0x000B`, Usage `0x0000` (Interface 2, `MI_02`).

Settings reports `0x04`, `0x05`, `0x06` and `0x08` share this header.
```text
[0] Report ID
[1] Total packet length in bytes
[2] Profile index (0x01)
[3..] Payload
```

### Report Catalog

| Report ID | Length | Description |
|-----------|--------|-------------|
| `0x0C` | 10 bytes | **Commit Burst Header** (leads every apply burst) |
| `0x04` | 56 bytes | **Sensor & DPI Table** (DPI stages, LOD, Ripple, Angle Snap, Motion Sync) |
| `0x05` | 15 bytes | **Power & Debounce** (Idle sleep, deep sleep, key debounce time) |
| `0x06` | 9 bytes | **Polling Rate** (125 Hz, 250 Hz, 500 Hz, 1000 Hz) |
| `0x08` | 59 bytes | **18-slot Button Table** (actions, shortcuts, macros) |
| `0x09` | 64 bytes | **Macro upload** (three transfers per block) |
| `0xA0` | 8 bytes | **Read request and status** |
| `0x0B` | 8 bytes via USB, 10 via 2.4 GHz | **Firmware signature** |

## 2. Integrity & Checksums

### Config Blocks (`0x04`, `0x05`, `0x08`)
Checksum is a 16-bit big-endian sum:
```text
sum = sum(buf[3..check_offset]) & 0xFFFF
buf[check_offset] = (sum >> 8) & 0xFF
buf[check_offset + 1] = sum & 0xFF
```
- Report `0x04`: check offset 50..52
- Report `0x05`: check offset 11..13
- Report `0x08`: check offset 57..59

### Complement Pair Commands (`0x06`, `0x0C`)
Each parameter byte is encoded as `[value, 0xFF - value]`.
- Polling Rate:
  - 1000 Hz: `0x01` (`0xFE`)
  - 500 Hz: `0x02` (`0xFD`)
  - 250 Hz: `0x04` (`0xFB`)
  - 125 Hz: `0x08` (`0xF7`)

## 3. Transmission Sequence (Apply Burst)

The GUI sends a burst directly for an edit only when it has a validated
snapshot for the current connection. Pending DPI edits stay outside
the burst until **Apply DPI**. Applying a local profile or resetting the mouse
requires explicit confirmation. Assigning a macro from a local profile also
requires confirmation because report `0x08` replaces the entire button table.
The GUI cancels pending confirmations on sleep or reconnection and never
retries a write on a newly opened handle, even if the device path matches.

When settings are applied, the driver transmits the reports in this strict sequence:
1. Report `0x0C` (Commit lead)
2. Report `0x04` (Sensor & DPI)
3. Report `0x05` (Power & Debounce)
4. Report `0x06` (Polling rate)
5. Report `0x08` (Button mappings)

After each report, including the last, the driver waits **500 ms for the 2.4 GHz
receiver** or **15 ms for wired USB**. The receiver delay prevents rapid
configuration writes from leaving the polling rate unchanged. It was validated
with `evhz` at 125, 250, 500 and 1000 Hz; see the
[investigation and hardware evidence](wireless-polling-investigation.md).
The five wireless reports take about 2.5 seconds. Each assigned macro in a
local profile adds three `0x09` pages after the button table, taking another
3 seconds over wireless or 600 ms over USB.

## 4. Hardware Macro Storage (Report `0x09`)
The target is a one-based button table index. Left, right, middle, forward
and back use IDs 1, 2, 3, 7 and 8. The assignment sends `0x0C`, then
`0x08` with action `12 00 <id>`, followed by three `0x09` pages targeting
the same ID. At least one left-click mapping must remain. A partial transfer
can already have changed the button.

Each local profile stores a separate copy of the sequence for each assigned
button. Before the first report, the app validates all bound sequences and
blocks local uploads if a button has only a macro slot. A local assignment
sends the selected block first, followed by the other bound blocks without
repeating `0x0C` or `0x08`. Live edits only upload the selected block.

On the FA60 and FA61 a feature GET can stall the next SET. On the FA60
this also happened after several seconds.
Only the fixed `0x0C` lead-in can be retried on a broken pipe, twice on
the same handle after 100 and 500 ms. No settings or macro page has been
sent at this point. The first failed payload stops the transfer. The app
keeps the previous local
assignment, warns about incomplete device state and never attempts an automatic
rollback. Reapply the intended sequences explicitly after checking the device.

| Block offset | Meaning |
| --- | --- |
| 0 | Playback mode. 0 runs a fixed count, 1 repeats until a key press, 2 repeats while held. |
| 4 | Fixed count from 1 to 255. The other modes send 1. |
| 25 | Number of events, up to 50. |
| 26–125 | Pairs of delay and HID usage. Bits 0–6 hold an odd number of 10 ms ticks from 1 to 127. Bit 7 marks release. |
| 126–127 | Big-endian sum of bytes 0–125. |

Each event uses its own delay if set, otherwise it inherits the macro's
default. Modifiers use `E0`–`E7`. Mouse actions use `F1` (left), `F2` (right),
`F3` (middle), `F4` (back) and `F5` (forward). To match X3.exe, the
encoder sets bit zero of each delay on upload. A requested 40, 70, 100,
50 ms sequence therefore sends 50, 70, 110, 50 ms. This also applies to
saved profiles. File exchange retains the original requested intervals.

Each page starts with `09 <length> <id> <page>`. Pages 0, 1 and 2 carry
60, 60 and 8 payload bytes respectively. All transfers use 64 bytes with
zero padding. Wireless page 2 declares length `0C`. All other pages declare
`40`. Wait 1000 ms per wireless page or 200 ms per wired page.
See the [X3 executable evidence](reverse-engineering.md#x3-macro-encoding).

## 5. Battery & Status Reporting (Report `0x03`)
- Received on Usage Page `0x000A` (endpoint `0x83`) as 5-byte unsolicited input reports:
  - **Battery / Sleep status** (sent every ~2 s over 2.4 GHz): `03 10 40 <awake> <level>`
    - `buf[1..=2]` (`0x10 0x40`, LE `0x4010`): model byte `10` followed by battery/sleep event `40`. Related models share this value. The frame contains no voltage.
    - `buf[3]`: `0x00` = device asleep, non-zero (`0x01`) = awake.
    - `buf[4]`: discrete charge level `1..=10` representing `10%..=100%` in 10% steps (`level * 10`, e.g. `0x06` = 60%).
  - **Config write ACK**: `03 10 50 00 <report_id>` (`0x5010` LE).
  - **Config write NACK / error**: `03 10 ff ff 00`.
- Over wired USB (`PID 0xFA61`), the mouse does not emit `03 10 40 ...` battery reports; the official software displays `"Charging..."`.

## 6. Settings readback

The [report in issue #7](https://github.com/enthonyaraujo/attack-shark-x3-linux/issues/7)
suggested the mailbox handshake. On both tested X3 connections, send
`A0 <id> <length> 00 01 00 00 00` as a feature report. Wait 500 ms,
then read `A0` up to ten times at 100 ms intervals. When the first two
bytes are `A0 01`, read the requested feature. Use **length** bytes for
wired USB (`1D57:FA61`) and **length + 2** for 2.4 GHz (`1D57:FA60`).
Byte 1 of the response must equal that connection's full transfer size.

A ready status can still precede an empty, truncated or stale response.
Discard a frame with the wrong length, ID, declared size or profile. Check
status again within the same ten polls. On timeout or a failed GET, the app
waits 100 ms and requests just that report once more. Only the second
firmware request allows up to 20 polls. A failed read-request SET can be
retried after 100 and 500 ms, shared across both attempts for the same
report. A known disconnect or permission error stops the read. These retries
never send configuration data or reopen the device.

| Requested ID | Request length | USB reply | 2.4 GHz reply | Observed values |
| --- | ---: | ---: | ---: | --- |
| `0B` | 8 | 8 | 10 | Signature `10 00` |
| `06` | 9 | 9 | 11 | `01 FE`, 1000 Hz |
| `04` | 56 | 56 | 58 | Active 800 DPI, stages 800, 1000, 2400, 3200, 5000, 26000 |
| `05` | 15 | 15 | 17 | Sleep 30 s, deep sleep 10 min, debounce 8 ms |
| `08` | 59 | 59 | 61 | Factory button mapping |

The app accepts a full snapshot only after checking each ID, returned length,
profile 1, the `10xx` signature, polling complement, sensor indicator `01`,
a six-stage DPI table with an enabled active stage, checksums and lossless
re-encoding of settings. In report `0x04`, byte 5 selects the enabled stages
using the low six bits (`0x3F` enables all six). Byte 24 selects the active
stage, numbered from 1. Bytes 25–48 hold eight RGB triplets. The editor
retains both extra colors when changing a six-stage table.

Checksum offsets stay fixed. Neither connection returns macro sequences
through these queries. A timeout leaves local settings
available. Invalid data such as a bad checksum or an unknown firmware
signature stops the read immediately. Only a valid battery report can indicate
sleep. The app can retry after wake or via **Read mouse**.

### Checking a write

After a successful send with automatic readback enabled, the GUI
reads a fresh snapshot on the same connection. It compares the re-encoded
sensor, power, polling and button reports with the bytes sent. After an
assignment through **Assign & Upload** it compares only the button table.
Neither check reads the sequence stored in a macro block. Macro playback and
persistence across a power cycle still require separate checks.

A mismatch displays a warning and refreshes the live view from the mouse.
An explicitly selected local profile stays local. A failed read invalidates the
live view, and a reconnect discards any outstanding check. Neither condition
replays the write. Setting `auto_connect = false` skips the check.

## 7. Hardware verification

1. Connect the X3 by USB cable or wake it on the receiver. Run `cargo run --locked -- --diagnose-readback`.
   Compare the printed values with the GUI and the polling rate measured during continuous movement.
   To exercise the background reader with the main HID handles open, close the GUI and run
   `cargo test --locked --lib read_wireless_snapshot_with_gui_handles_open -- --ignored`
   with the cable disconnected. For USB, use `read_wired_snapshot_with_gui_handles_open`
   instead. Both tests check which connection was selected.
   On the tested FA60 with firmware `0x1000`, six consecutive reads with the
   X3 awake returned identical settings. Five took 3.02–3.13 s. One took
   10.05 s and recovered from a transport timeout and an empty power reply.
   The receiver can still time out even when the last battery report says awake.
2. Open the app, verify the temporary mouse view and use **Copy** to copy the settings.
   Check that the original saved profile is unchanged. Test a disconnect during a read.
3. For a separate write test, record the original side-button action and use a button
   without a valuable stored macro. Upload one C tap at 50 ms in **Fixed count** mode.
   In an empty text editor, check that one press produces exactly 1, 3 and 7
   characters for the corresponding **Runs** setting. Check that **While held**
   stops on release and **Until a key is pressed** stops on a key press.
   Use **Assign & Upload** after each change.
4. Repeat the playback checks on USB and 2.4 GHz. Restore the original button
   action afterwards.
5. To check profile isolation, use two local copies of the same known settings
   and a spare side button. In **Macro Manager**, use **Save to profile** for
   one A tap in the first profile and one B tap in the second. Reopen the app.
   Select the first, second and first profiles in turn, confirming **Apply
   profile…** each time. Press the button once after each completed transfer.
   Expect `aba` in a blank editor with Caps Lock off. Restore the original
   settings after the test. Run this check only if you can restore every
   affected assignment and sequence.

On 2026-12-21, the X3 owner reported that all five playback checks passed
on both connections. The background reader also passed on both. An isolated
USB firmware response identified profile 2 and was rejected. Five subsequent
USB snapshots and a final wireless read matched all 139 re-encoded bytes of
the original sensor, power, polling and button reports. The [mixed macro
test](reverse-engineering.md#x3-macro-encoding) used the receiver.
