# Rust ESP32-C3 + Heltec WFT0213CZ16LW

A commented Rust example showing **Hallo HPW** alongside a QR code for
**https://www.hp-weidinger.at/**, with configurable text/background colors.
Uses esp-hal for hardware access, embedded-hal interfaces, and embedded-graphics
for the font and drawing. Display initialization and drawing sections are
clearly marked in `examples/esp32c3.rs` and `src/lib.rs`.

## Library and shades

The root package is a reusable `no_std` library (`rust_epaper_display`), with no
ESP32 dependency in its library dependencies. `examples/esp32c3.rs` contains the
board setup and runnable demo. Add it to another project with:

```toml
[dependencies]
rust-epaper-display = { path = "/path/to/rust_epaper_display" }
```

`Color` has nine variants: `White`, `Black25`, `Black50`, `Black75`, `Black100`,
`Red25`, `Red50`, `Red75`, `Red100`. White is always solid.
The percentage is pixel coverage, not calibrated optical brightness.
Black and red shades mix their color with white.
A fixed 2x2 ordered pattern is anchored to canvas coordinates. Shaded drawing
replaces existing pixels rather than blending with their previous color.
The physical panel still uses only black, red, and white; the raster is visible
up close. For small text use solid colors; QR codes always remain solid black/white.

```rust
use rust_epaper_display::{Canvas, Color};
let mut canvas = Canvas::new();
canvas.set_background(Color::Black25);
// Use Color::Red50 as the background argument of draw_text_with_background.
```

Library status logs use the `log` facade. The example installs a USB logger;
other applications can supply their own logger or leave logging disabled.

## Hardware and wiring

The ribbon marking **WFT0213CZ16LW** identifies the 104 x 212, black/white/red,
UC8151/IL0373 family (GDEW0213Z16 in GxEPD2). The PCB marking `V2` alone does
not identify the controller. The originally linked Heltec-213R-V2 library
uses an incompatible 122 x 250 controller protocol.

Disconnect USB before rewiring. Use the board's **printed GPIO labels**, not
physical header positions or breadboard numbers.

| Display | ESP32-C3 |
|---|---|
| VCC | **3V3**, never 5V |
| GND | GND |
| CLK | **4 / IO4** |
| SDI / DIN | **6 / IO6** |
| CS | **7 / IO7** |
| D/C | **5 / IO5** |
| BUSY | **10 / IO10** |

Both devices use 3.3 V logic. No level shifter, separate MISO wire, or reset
wire is used. This seven-pin module does not expose hardware RESET. BUSY is connected to GPIO10.

## Build, deploy, and monitor

Verified toolchain: Rust 1.94.1. Dependencies are recorded in Cargo.lock.

```sh
rustup target add riscv32imc-unknown-none-elf
cargo install espflash --version 4.5.0 --locked
cargo run --release --example esp32c3 -- --port /dev/cu.usbmodem3101
```

`cargo run` builds, flashes, and monitors. Flashing replaces existing firmware.
Port names can change; inspect with `espflash list-ports`. Ctrl-C exits the monitor.
If download mode fails, hold BOOT, tap RST, release BOOT, then retry.

Build without flashing:

```sh
cargo build --release --example esp32c3 --locked
```

Monitor already-installed firmware:

```sh
espflash monitor --port /dev/cu.usbmodem3101
```

Diagnostics use native USB Serial/JTAG. They begin after a two-second delay.
The firmware refreshes once per boot, then prints ALIVE every five seconds.

## BUSY behavior on this physical module

BUSY is **active LOW**, and HIGH means ready. Command **0x12 is display refresh**,
not software reset. Black and red image uploads use **0x10 and 0x13**.

The independent, correct-model GxEPD2 reference produced visible red `HELLO`
and black `GXEPD2`, confirmed by the user, **despite BUSY timeouts**. With a
20-second limit it failed to update; a 60-second limit produced the text.
The exact reason for this module's BUSY behavior remains unresolved.

The Rust adapter follows that reference sequence: initialize RAM white,
re-arm the full RAM window for the new frame, upload both planes, issue refresh,
and power off analog circuitry afterward. It does not enter deep sleep.
Stage-specific BUSY budgets start the transfer promptly:

- **Power-on: 1 second** before continuing with the reference-compatible upload.
- **Refresh: 60 seconds**, preserving the budget required by the physical test.
- **Power-off: 1 second** before returning a readiness report.

The RAM/image transfer begins about three seconds after boot, including the
two-second USB-monitor attachment delay. With persistent BUSY, the complete
sequence takes roughly one minute rather than two. Ready stages proceed
immediately without exhausting their budget. Timing constants are grouped near
the top of `src/lib.rs`.

BUSY timeouts generate warnings and do not discard the frame before upload.
SPI and GPIO errors still abort. The final `DISPLAY` log reports readiness
separately for power-on, refresh, and power-off. It does not claim successful
visual output based only on SPI transmission or an already-LOW BUSY input.
Do not remove BUSY or leave it floating to bypass diagnostics.

## Change the text and maintain the code

- `examples/esp32c3.rs`: MESSAGE, font, position, GPIO assignments, marked initialization
  and display sections. The landscape canvas is **212 x 104**.
- `src/lib.rs`: controller adapter, RAM window/planes, bounded waits,
  explicit timeout reports, and regression tests.

`display::Canvas` supports `display::Color::Black100`, `Red100`, and `White`.
Set `BACKGROUND_COLOR`, `TEXT_COLOR`, `TEXT_BACKGROUND_COLOR`, MESSAGE, and QR_URL in `examples/esp32c3.rs`.
The example uses black text in a 50% red rectangle on a white canvas. Fill the entire canvas before drawing content:

```rust
canvas.set_background(display::Color::Black100);
```

This fills the entire image and erases previous content. Each text style
chooses its own color:

```rust
let text = Text::new(
    MESSAGE,
    Point::new(15, 40),
    MonoTextStyle::new(&FONT_10X20, display::Color::Red100),
);
display::draw_text_with_background(&mut canvas, &text, display::Color::White).unwrap();
```

`draw_text_with_background` measures the text with embedded-graphics, fills its
bounding rectangle, and then draws the text. Spaces and multiple lines are included;
the position retains the text's baseline. It also works with `canvas.clipped(...)`.
Use `text.draw(&mut canvas)` for transparent text without a background rectangle.

Use `Color::Red100` for solid red text. All drawing APIs accept all nine variants.
`canvas.clear(color)` provides the same full-canvas fill via DrawTarget.
Drawing over a pixel replaces its previous color, including when switching between black and red. The example uses FONT_6X10 (basic ASCII) so the text fits beside the QR code.

Hardware SPI currently runs at a conservative **100 kHz**, mode 0, MSB first,
for the jumper-wire connection. After flashing this version, the user confirmed
that "Hallo Hans-Peter!" was cleanly readable without the reported artifacts.
Set `SPI_FREQUENCY_KHZ` in `examples/esp32c3.rs` to change the clock. The HAL rejects
frequencies below approximately 78 kHz. The successful 100-kHz test does not
by itself prove the exact electrical cause of the earlier artifacts. Text length does not change the two 2756-byte frame sizes.
Text outside the 212 x 104 canvas is clipped and produces a console warning;
use explicit line breaks or a smaller font for longer text.

## Shapes example and drawing API

Flash and monitor the second example, showing all five shapes and text:

```sh
cargo run --release --example shapes -- --port /dev/cu.usbmodem3101
```

All coordinates, sizes, diameters and line thicknesses are in pixels.
Rectangle and circle outlines are drawn **inside** their bounding boxes;
lines are centered on their endpoints. Zero thickness draws nothing.
Shapes outside the canvas are clipped. All colors and shades are supported.
Circle position means the **top-left of its bounding box**, not its center.

```rust
canvas.draw_rectangle(Point::new(4, 22), Size::new(42, 30), 3, Color::Black100);
canvas.draw_filled_rectangle(Point::new(56, 22), Size::new(42, 30), Color::Red50);
canvas.draw_circle(Point::new(112, 22), 30, 3, Color::Red100);
canvas.draw_filled_circle(Point::new(164, 22), 30, Color::Black50);
canvas.draw_line(Point::new(6, 65), Point::new(96, 65), 3, Color::Red75);
```

## Portrait LCARS example

`examples/lcars.rs` simulates a LCARS-inspired **Lights** panel in portrait
(**104 x 212**), with rounded **On**, **Off**, **Up**, and **Down** buttons,
segmented red rails and a black background. This is a static display simulation;
no touch or button input is connected. A local `DrawTarget` adapter rotates
portrait coordinates into the existing canvas without a second framebuffer.
The other examples keep their landscape orientation.

```sh
cargo run --release --example lcars -- --port /dev/cu.usbmodem3101
```

## QR code

`QR_URL` is encoded locally using qrcodegen-no-heap 1.8.1. No Wi-Fi connection
or heap allocator is needed. The exact encoded URL includes the trailing slash.
The QR code uses medium error correction (automatically boosted if it fits),
two display pixels per module, and a four-module white quiet zone. It sits at
(130, 10); text is clipped to a separate area on the left. The QR patch remains
black/white regardless of BACKGROUND_COLOR or TEXT_COLOR for scan contrast.

`Canvas::draw_qr_code(text, origin, scale)` validates that the complete code and
quiet zone fit before changing any pixels. Payloads are limited to QR versions
1..4 to keep memory bounded. Longer URLs or larger scales can return an error.
An independent QR decoder verifies the actual native framebuffer in host tests.

## Validation

```sh
cargo fmt --check
cargo clippy --release --examples --locked -- -D warnings
cargo test --lib --target aarch64-apple-darwin --locked
```

The host tests compile the actual adapter source and verify text rendering,
rotation/clipping, frame transmission despite reported BUSY timeouts, and
fatal SPI errors. Replace the host target for a different development machine.

## Sources and license

- [QR generator (no heap)](https://docs.rs/qrcodegen-no-heap/1.8.1/qrcodegen_no_heap/)
- [Independent QR decoder used in host tests](https://docs.rs/quircs/0.10.3/quircs/)
- [Controller mapping](https://github.com/ZinggJM/GxEPD2/blob/master/examples/GxEPD2_Example/GxEPD2_display_selection_new_style.h)
- [GxEPD2_213c protocol](https://github.com/ZinggJM/GxEPD2/blob/master/src/epd3c/GxEPD2_213c.cpp)
- [GxEPD2 timeout behavior](https://github.com/ZinggJM/GxEPD2/blob/master/src/GxEPD2_EPD.cpp)
- [epd-waveshare 2.13bc](https://github.com/caemor/epd-waveshare/blob/master/src/epd2in13bc/mod.rs)
- [Independent experiment with the same ribbon marking](https://github.com/kristianlm/atmega328-eink-heltec)

GPL-3.0-or-later; see LICENSE. Protocol adaptation references GxEPD2 (GPL-3.0),
epd-waveshare (ISC), and the historical Heltec-213R-V2 adapter (GPL-3.0).

## Verified behavior

The user confirmed red **Hello, Rust!** on white, including with the shorter
power-on wait. Board logs show image upload after the 1,000 ms power-on budget,
with the refresh budget remaining 60,000 ms and power-off ready after 20 ms.
The working sequence and serial status messages are retained in the standard
build. The cause of the anomalous BUSY behavior remains unresolved.

## Verified QR output (2026-11-20)

Flashed the 100-kHz hardware-SPI build with `Hallo HPW` on the left and the
74 x 74 QR patch on the right. The user confirmed both visible output and a
successful phone scan of https://www.hp-weidinger.at/. All 13 host tests,
including independent decoding of the native framebuffer, passed; release
build, formatting, and Clippy also passed.
