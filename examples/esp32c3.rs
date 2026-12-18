#![no_std]
#![no_main]

use rust_epaper_display as display;

// Metadata required by the ESP-IDF second-stage bootloader used by espflash.
esp_bootloader_esp_idf::esp_app_desc!();

use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_8X13_BOLD},
    prelude::*,
    primitives::Rectangle,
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

// Change this text without touching the display driver.
const MESSAGE: &str = "Hallo\nFrom the display";
const QR_URL: &str = "https://www.hp-weidinger.at/";
const BACKGROUND_COLOR: display::Color = display::Color::White;
const TEXT_COLOR: display::Color = display::Color::Black100;
// Color of the automatically sized rectangle behind MESSAGE.
const TEXT_BACKGROUND_COLOR: display::Color = display::Color::Red50;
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
    // Landscape canvas: 212 x 104. Set the background before drawing content.
    // The text gets its own filled background rectangle below.
    let mut canvas = display::Canvas::new();
    canvas.set_background(BACKGROUND_COLOR);
    let text = Text::new(
        MESSAGE,
        Point::new(8, 52),
        MonoTextStyle::new(&FONT_8X13_BOLD, TEXT_COLOR),
    );
    // embedded-graphics clips pixels safely; make unintended clipping visible
    // in the log rather than mistaking cut-off glyphs for a transfer problem.
    let text_area = Rectangle::new(Point::new(8, 0), Size::new(114, 104));
    let bounds = text.bounding_box();
    if bounds.intersection(&text_area) != bounds {
        esp_println::println!(
            "WARN: text exceeds the area left of the QR code; use line breaks or shorter text"
        );
    }
    display::draw_text_with_background(
        &mut canvas.clipped(&text_area),
        &text,
        TEXT_BACKGROUND_COLOR,
    )
    .unwrap();
    // Two physical pixels per QR module; the white quiet zone is included.
    let qr_size = canvas
        .draw_qr_code(QR_URL, Point::new(130, 10), 2)
        .expect("QR URL is too long or the QR code does not fit");
    esp_println::println!(
        "QR: url={} size={}x{}",
        QR_URL,
        qr_size.width,
        qr_size.height
    );
    esp_println::println!("DRAW: uploading text={:?}", MESSAGE);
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
