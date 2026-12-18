#![no_std]
#![no_main]

use rust_epaper_display as display;

// Metadata required by the ESP-IDF second-stage bootloader used by espflash.
esp_bootloader_esp_idf::esp_app_desc!();

use embedded_graphics::{
    mono_font::{
        MonoTextStyle,
        ascii::{FONT_6X10, FONT_8X13_BOLD},
    },
    prelude::*,
    primitives::{PrimitiveStyle, Rectangle, RoundedRectangle},
    text::{Alignment, Text},
};
use esp_hal::{
    delay::Delay,
    gpio::{Input, InputConfig, Level, Output, OutputConfig},
    spi::{
        Mode,
        master::{Config, Spi},
    },
    time::Rate,
};

// Conservative SPI clock for jumper wires. This HAL rejects clocks below ~78 kHz.
const SPI_FREQUENCY_KHZ: u32 = 100;

#[esp_hal::main]
fn main() -> ! {
    // SAFETY: single-core startup, before peripherals/interrupt handlers are set up.
    // No other execution context accesses the logger during registration.
    unsafe {
        log::set_logger_racy(&LOGGER).unwrap();
        log::set_max_level_racy(log::LevelFilter::Info);
    }
    let p = esp_hal::init(esp_hal::Config::default());
    let mut delay = Delay::new();

    // Allow the USB monitor to attach before the first log messages.
    delay.delay_millis(2000);
    esp_println::println!("BOOT: ESP32-C3 WFT0213CZ16 / UC8151 demo");
    esp_println::println!("Pins: CLK=4 MOSI=6 CS=7 DC=5 BUSY=10");
    esp_println::println!("SPI: hardware, {}kHz, mode0, MSB first", SPI_FREQUENCY_KHZ);

    // ===== DISPLAY INITIALIZATION =====
    // Pin numbers match the wiring table in README.md. No MISO/reset wire is used.
    let spi = Spi::new(
        p.SPI2,
        Config::default()
            .with_frequency(Rate::from_khz(SPI_FREQUENCY_KHZ))
            .with_mode(Mode::_0),
    )
    .expect("SPI configuration rejected; check SPI_FREQUENCY_KHZ")
    .with_sck(p.GPIO4)
    .with_mosi(p.GPIO6);
    let cs = Output::new(p.GPIO7, Level::High, OutputConfig::default());
    let dc = Output::new(p.GPIO5, Level::High, OutputConfig::default());
    let busy = Input::new(p.GPIO10, InputConfig::default());
    let mut panel = display::Panel::new(spi, cs, dc, busy);
    esp_println::println!("INIT: starting");
    panel
        .initialize(&mut delay)
        .expect("display initialization failed");
    esp_println::println!("INIT: configuration sent");
    // ===== END DISPLAY INITIALIZATION =====

    // ===== DISPLAY CONTENT AND REFRESH =====
    // Native portrait layout: 104 x 212, adapted to the library's landscape canvas.
    let mut canvas = display::Canvas::new();
    canvas.set_background(display::Color::Black100);
    draw_lcars(&mut Portrait(&mut canvas));
    esp_println::println!("DRAW: uploading portrait LCARS Lights simulation");
    let report = panel
        .show(&canvas, &mut delay)
        .expect("display SPI/GPIO transfer failed");
    esp_println::println!(
        "DISPLAY: sequence sent; power_on_ready={} refresh_ready={} power_off_ready={}",
        report.power_on_ready,
        report.refresh_ready,
        report.power_off_ready
    );
    if !report.power_on_ready || !report.refresh_ready || !report.power_off_ready {
        esp_println::println!(
            "WARN: BUSY completion not fully confirmed; verify the image visually"
        );
    }
    // ===== END DISPLAY CONTENT AND REFRESH =====

    // Refresh once. Repeated refreshes cause unnecessary flashing and wear.
    loop {
        delay.delay_millis(5000);
        esp_println::println!("ALIVE: idle; display is not refreshed again");
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("PANIC: {}", info);
    // Stop here so the error remains visible; reset to retry after fixing wiring.
    loop {
        core::hint::spin_loop();
    }
}

// Keep USB logging in the hardware example; the library is board-independent.
struct UsbLogger;
static LOGGER: UsbLogger = UsbLogger;
impl log::Log for UsbLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        esp_println::println!("{}", record.args());
    }
    fn flush(&self) {}
}

/// Portrait (104 x 212) view without a second framebuffer.
/// Rotate drawing coordinates into the existing landscape canvas (212 x 104).
struct Portrait<'a>(&'a mut display::Canvas);
impl OriginDimensions for Portrait<'_> {
    fn size(&self) -> Size {
        Size::new(104, 212)
    }
}
impl DrawTarget for Portrait<'_> {
    type Color = display::Color;
    type Error = core::convert::Infallible;
    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        // Clip before rotation so out-of-bounds pixels cannot wrap into view.
        self.0.draw_iter(
            pixels
                .into_iter()
                .filter(|Pixel(p, _)| p.x >= 0 && p.x < 104 && p.y >= 0 && p.y < 212)
                .map(|Pixel(p, color)| Pixel(Point::new(p.y, 103 - p.x), color)),
        )
    }
}

/// Static LCARS-inspired mock-up: these buttons do not handle physical input.
fn draw_lcars(target: &mut Portrait<'_>) {
    use display::Color::*;

    // Rounded LCARS elbow: the black inset leaves a sidebar and a top rail.
    RoundedRectangle::with_equal_corners(
        Rectangle::new(Point::new(4, 4), Size::new(96, 42)),
        Size::new(16, 16),
    )
    .into_styled(PrimitiveStyle::with_fill(Red100))
    .draw(target)
    .unwrap();
    Rectangle::new(Point::new(20, 20), Size::new(84, 28))
        .into_styled(PrimitiveStyle::with_fill(Black100))
        .draw(target)
        .unwrap();
    Text::with_alignment(
        "Lights",
        Point::new(62, 37),
        MonoTextStyle::new(&FONT_8X13_BOLD, White),
        Alignment::Center,
    )
    .draw(target)
    .unwrap();

    // Segmented left rail, with a matching segment for each button.
    for (y, shade) in [(56, Red25), (88, Red50), (120, Red75), (152, Red100)] {
        Rectangle::new(Point::new(4, y), Size::new(16, 26))
            .into_styled(PrimitiveStyle::with_fill(shade))
            .draw(target)
            .unwrap();
    }
    for (label, y, color) in [
        ("On", 56, White),
        ("Off", 88, White),
        ("Up", 120, White),
        ("Down", 152, White),
    ] {
        RoundedRectangle::with_equal_corners(
            Rectangle::new(Point::new(28, y), Size::new(72, 26)),
            Size::new(12, 12),
        )
        .into_styled(PrimitiveStyle::with_fill(color))
        .draw(target)
        .unwrap();
        // 6x10 baseline offset centers the labels within the 26-pixel buttons.
        Text::with_alignment(
            label,
            Point::new(64, y + 16),
            MonoTextStyle::new(&FONT_6X10, Black100),
            Alignment::Center,
        )
        .draw(target)
        .unwrap();
    }

    // Bottom rail and a small system identifier complete the LCARS silhouette.
    RoundedRectangle::with_equal_corners(
        Rectangle::new(Point::new(4, 184), Size::new(96, 24)),
        Size::new(10, 10),
    )
    .into_styled(PrimitiveStyle::with_fill(Red100))
    .draw(target)
    .unwrap();
    Rectangle::new(Point::new(20, 184), Size::new(84, 12))
        .into_styled(PrimitiveStyle::with_fill(Black100))
        .draw(target)
        .unwrap();
    Text::new(
        "LCARS Ex",
        Point::new(40, 193),
        MonoTextStyle::new(&FONT_6X10, White),
    )
    .draw(target)
    .unwrap();
}
