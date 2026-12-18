#![no_std]
#![no_main]

use rust_epaper_display as display;

// Metadata required by the ESP-IDF second-stage bootloader used by espflash.
esp_bootloader_esp_idf::esp_app_desc!();

use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_6X10},
    prelude::*,
    text::Text,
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
    // Landscape canvas: 212 x 104 pixels. Outlines stay within their bounds.
    let mut canvas = display::Canvas::new();
    canvas.set_background(display::Color::White);
    let text = Text::new(
        "Formen & Text",
        Point::new(4, 12),
        MonoTextStyle::new(&FONT_6X10, display::Color::Black100),
    );
    display::draw_text_with_background(&mut canvas, &text, display::Color::Red25).unwrap();

    // Upper row: rectangle outline and filled rectangle.
    canvas.draw_rectangle(
        Point::new(4, 22),
        Size::new(42, 30),
        3,
        display::Color::Black100,
    );
    canvas.draw_filled_rectangle(Point::new(56, 22), Size::new(42, 30), display::Color::Red50);
    // Circles use the top-left of their bounding box and a diameter in pixels.
    canvas.draw_circle(Point::new(112, 22), 30, 3, display::Color::Red100);
    canvas.draw_filled_circle(Point::new(164, 22), 30, display::Color::Black50);

    // Lower row: lines with different thicknesses, directions and shades.
    canvas.draw_line(
        Point::new(6, 65),
        Point::new(96, 65),
        1,
        display::Color::Black100,
    );
    canvas.draw_line(
        Point::new(6, 76),
        Point::new(96, 76),
        3,
        display::Color::Red75,
    );
    canvas.draw_line(
        Point::new(112, 65),
        Point::new(194, 86),
        5,
        display::Color::Black75,
    );
    Text::new(
        "Rechtecke / Kreise / Linien",
        Point::new(4, 100),
        MonoTextStyle::new(&FONT_6X10, display::Color::Black100),
    )
    .draw(&mut canvas)
    .unwrap();
    esp_println::println!("DRAW: uploading all shapes and text");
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
