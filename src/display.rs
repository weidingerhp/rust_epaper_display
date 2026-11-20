//! WFT0213CZ16 (GDEW0213Z16), UC8151/IL0373, 104 x 212, black/white/red.
//! Protocol checked against GxEPD2_213c and epd-waveshare::epd2in13bc.
//! BUSY is active LOW. 0x12 is DISPLAY REFRESH, NOT a software reset.
//! The seven-pin Heltec board does not expose hardware RESET; power-cycle
//! the display to recover from deep sleep. This driver never enters deep sleep.
#[cfg(target_os = "none")]
use esp_println::println as trace;
#[cfg(not(target_os = "none"))]
use std::println as trace;

use embedded_graphics::{
    pixelcolor::raw::RawU2,
    prelude::*,
    primitives::{PrimitiveStyle, Rectangle},
};
use embedded_hal::{
    delay::DelayNs,
    digital::{InputPin, OutputPin},
    spi::SpiBus,
};
use qrcodegen_no_heap::{QrCode, QrCodeEcc, Version};

const WIDTH: usize = 104;
const HEIGHT: usize = 212;
const ROW_BYTES: usize = WIDTH / 8;
const BUFFER_SIZE: usize = ROW_BYTES * HEIGHT;

// Start the validated transfer sequence promptly on this module even when
// BUSY sticks LOW at power-on. Keep the full refresh budget: shortening it
// previously prevented visible output in the independent reference test.
const POWER_ON_TIMEOUT_MS: u32 = 1_000;
const REFRESH_TIMEOUT_MS: u32 = 60_000;
const POWER_OFF_TIMEOUT_MS: u32 = 1_000;

/// The three physical panel colors; each pixel belongs to at most one plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "The example selects two colors; all three remain part of the drawing API."
)]
pub enum Color {
    White,
    Black,
    Red,
}
impl PixelColor for Color {
    type Raw = RawU2;
}
impl Color {
    const fn plane_bytes(self) -> (u8, u8) {
        match self {
            Self::White => (0xFF, 0xFF),
            Self::Black => (0x00, 0xFF),
            Self::Red => (0xFF, 0x00),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum QrError {
    DataTooLong,
    DoesNotFit,
}

pub struct Canvas {
    black: [u8; BUFFER_SIZE],
    red: [u8; BUFFER_SIZE],
}
impl Canvas {
    pub fn new() -> Self {
        let (black, red) = Color::White.plane_bytes();
        Self {
            black: [black; BUFFER_SIZE],
            red: [red; BUFFER_SIZE],
        }
    }

    /// Draw a black/white QR code including its four-module white quiet zone.
    /// Refuse clipping or zero scaling: either would make a code unreadable.
    /// Fixed stack buffers cover versions 1..4; no allocator is required.
    pub fn draw_qr_code(&mut self, text: &str, origin: Point, scale: u32) -> Result<Size, QrError> {
        const MAX_VERSION: Version = Version::new(4);
        const QUIET: i32 = 4;
        let mut temporary = [0u8; MAX_VERSION.buffer_len()];
        let mut output = [0u8; MAX_VERSION.buffer_len()];
        let qr = QrCode::encode_text(
            text,
            &mut temporary,
            &mut output,
            QrCodeEcc::Medium,
            Version::MIN,
            MAX_VERSION,
            None,
            true,
        )
        .map_err(|_| QrError::DataTooLong)?;
        let pixels = (qr.size() as u32 + 2 * QUIET as u32)
            .checked_mul(scale)
            .ok_or(QrError::DoesNotFit)?;
        if scale == 0
            || origin.x < 0
            || origin.y < 0
            || pixels > HEIGHT as u32
            || pixels > WIDTH as u32
            || origin.x as u32 > HEIGHT as u32 - pixels
            || origin.y as u32 > WIDTH as u32 - pixels
        {
            return Err(QrError::DoesNotFit);
        }
        let size = Size::new(pixels, pixels);
        // A white patch is essential even when the surrounding background is black/red.
        Rectangle::new(origin, size)
            .into_styled(PrimitiveStyle::with_fill(Color::White))
            .draw(self)
            .unwrap();
        for y in 0..qr.size() {
            for x in 0..qr.size() {
                if qr.get_module(x, y) {
                    let point =
                        origin + Point::new((x + QUIET) * scale as i32, (y + QUIET) * scale as i32);
                    Rectangle::new(point, Size::new(scale, scale))
                        .into_styled(PrimitiveStyle::with_fill(Color::Black))
                        .draw(self)
                        .unwrap();
                }
            }
        }
        Ok(size)
    }

    /// Fill the entire canvas with a background color, erasing previous content.
    /// Call before drawing text; glyphs replace the background only where drawn.
    pub fn set_background(&mut self, color: Color) {
        let (black, red) = color.plane_bytes();
        self.black.fill(black);
        self.red.fill(red);
    }
}
impl OriginDimensions for Canvas {
    fn size(&self) -> Size {
        Size::new(HEIGHT as u32, WIDTH as u32)
    }
}
impl DrawTarget for Canvas {
    type Color = Color;
    type Error = core::convert::Infallible;

    fn clear(&mut self, color: Color) -> Result<(), Self::Error> {
        self.set_background(color);
        Ok(())
    }

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for Pixel(p, color) in pixels {
            if p.x < 0 || p.x >= HEIGHT as i32 || p.y < 0 || p.y >= WIDTH as i32 {
                continue;
            }
            // Landscape rotation into the native 104-wide, 212-high framebuffer.
            let x = WIDTH - 1 - p.y as usize;
            let y = p.x as usize;
            let index = y * ROW_BYTES + x / 8;
            let mask = 0x80 >> (x % 8);
            // First remove either pigment, so drawing a new color also
            // erases a previous color at this position. Zero means pigment.
            self.black[index] |= mask;
            self.red[index] |= mask;
            match color {
                Color::Black => self.black[index] &= !mask,
                Color::Red => self.red[index] &= !mask,
                Color::White => {}
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum Error {
    Spi,
    Gpio,
    BusyTimeout,
}

/// BUSY completion is reported separately from successful SPI transmission.
/// GxEPD2 continued after BUSY timeouts on this exact panel and produced text.
#[derive(Debug)]
pub struct RefreshReport {
    pub power_on_ready: bool,
    pub refresh_ready: bool,
    pub power_off_ready: bool,
}

pub struct Panel<S, C, D, B> {
    spi: S,
    cs: C,
    dc: D,
    busy: B,
    power_on_ready: bool,
}
impl<S: SpiBus<u8>, C: OutputPin, D: OutputPin, B: InputPin> Panel<S, C, D, B> {
    pub fn new(spi: S, cs: C, dc: D, busy: B) -> Self {
        Self {
            spi,
            cs,
            dc,
            busy,
            power_on_ready: false,
        }
    }
    fn write(&mut self, data: bool, bytes: &[u8]) -> Result<(), Error> {
        if data {
            self.dc.set_high()
        } else {
            self.dc.set_low()
        }
        .map_err(|_| Error::Gpio)?;
        self.cs.set_low().map_err(|_| Error::Gpio)?;
        let result = self.spi.write(bytes).and_then(|_| self.spi.flush());
        let release = self.cs.set_high();
        result.map_err(|_| Error::Spi)?;
        release.map_err(|_| Error::Gpio)
    }
    fn command(&mut self, command: u8, data: &[u8]) -> Result<(), Error> {
        trace!("SPI: command=0x{:02X} data={:02X?}", command, data);
        self.write(false, &[command])?;
        for byte in data {
            self.write(true, &[*byte])?;
        }
        Ok(())
    }
    fn wait(&mut self, timeout_ms: u32, delay: &mut impl DelayNs) -> Result<(), Error> {
        trace!(
            "BUSY: waiting for HIGH (ready), active LOW, timeout={} ms",
            timeout_ms
        );
        let mut elapsed_ms = 0;
        loop {
            if self.busy.is_high().map_err(|_| Error::Gpio)? {
                trace!("BUSY: HIGH after {} ms", elapsed_ms);
                return Ok(());
            }
            if elapsed_ms >= timeout_ms {
                break;
            }
            if elapsed_ms % 5_000 == 0 {
                trace!("BUSY: LOW, elapsed={} ms", elapsed_ms);
            }
            let step_ms = (timeout_ms - elapsed_ms).min(10);
            delay.delay_ms(step_ms);
            elapsed_ms += step_ms;
        }
        trace!("BUSY: no HIGH observed within {} ms", timeout_ms);
        Err(Error::BusyTimeout)
    }
    /// Follow the reference library's bounded wait and continue behavior.
    /// SPI and GPIO failures remain fatal; only BUSY timeouts are recoverable.
    fn wait_report(
        &mut self,
        stage: &str,
        timeout_ms: u32,
        delay: &mut impl DelayNs,
    ) -> Result<bool, Error> {
        match self.wait(timeout_ms, delay) {
            Ok(()) => Ok(true),
            Err(Error::BusyTimeout) => {
                trace!(
                    "WARN: {} BUSY timeout; continuing GxEPD2-compatible sequence",
                    stage
                );
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }
    fn configure_full(&mut self) -> Result<(), Error> {
        self.command(0x06, &[0x17, 0x17, 0x17])?;
        self.command(0x00, &[0x8F])?;
        self.command(0x50, &[0x77])?;
        self.command(0x61, &[0x68, 0x00, 0xD4])?;
        self.command(0x50, &[0x77]) // GxEPD2_213c::_Init_Part.
    }
    fn window(&mut self) -> Result<(), Error> {
        self.command(0x91, &[])?;
        self.command(0x90, &[0, 103, 0, 0, 0, 211, 1])
    }
    fn white_plane(&mut self, command: u8) -> Result<(), Error> {
        self.command(command, &[])?;
        for _ in 0..BUFFER_SIZE {
            self.write(true, &[0xFF])?;
        }
        Ok(())
    }
    /// ===== DISPLAY INITIALIZATION: UC8151 / IL0373 =====
    pub fn initialize(&mut self, delay: &mut impl DelayNs) -> Result<(), Error> {
        delay.delay_ms(100);
        trace!("PANEL: WFT0213CZ16 / UC8151, 104x212, BUSY active LOW");
        // No synthetic reset or pre-initialization BUSY gate. Match the tested
        // GxEPD2_213c path, whose board also has no hardware reset connection.
        self.configure_full()?;
        self.command(0x04, &[])?;
        delay.delay_ms(1);
        self.power_on_ready = self.wait_report("power-on", POWER_ON_TIMEOUT_MS, delay)?;
        Ok(())
    }
    /// ===== DISPLAY: initialize RAM, upload both planes, refresh, power off =====
    pub fn show(
        &mut self,
        canvas: &Canvas,
        delay: &mut impl DelayNs,
    ) -> Result<RefreshReport, Error> {
        // GxEPD2's first writeScreenBuffer initializes both RAM planes white.
        // This does not trigger an extra physical refresh.
        trace!("RAM: initializing both planes white");
        self.window()?;
        self.white_plane(0x10)?;
        self.white_plane(0x13)?;
        self.command(0x92, &[])?;

        // Then writeImage reconfigures the display and re-arms its write area.
        self.configure_full()?;
        self.window()?;
        trace!("UPLOAD: black plane, {} bytes", BUFFER_SIZE);
        self.command(0x10, &[])?;
        for byte in &canvas.black {
            self.write(true, &[*byte])?;
        }
        let red_pixels: u32 = canvas.red.iter().map(|byte| byte.count_zeros()).sum();
        trace!(
            "UPLOAD: red plane, {} bytes, {} red pixels",
            BUFFER_SIZE, red_pixels
        );
        self.command(0x13, &[])?;
        for byte in &canvas.red {
            self.write(true, &[*byte])?;
        }
        self.command(0x92, &[])?;
        self.command(0x12, &[])?;
        delay.delay_ms(1);
        let refresh_ready = self.wait_report("refresh", REFRESH_TIMEOUT_MS, delay)?;
        // The tested GxEPD2 sequence always powers off here, including after a
        // refresh BUSY timeout. Never misreport this as a confirmed BUSY cycle.
        self.command(0x02, &[])?;
        delay.delay_ms(1);
        let power_off_ready = self.wait_report("power-off", POWER_OFF_TIMEOUT_MS, delay)?;
        Ok(RefreshReport {
            power_on_ready: self.power_on_ready,
            refresh_ready,
            power_off_ready,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::convert::Infallible;
    use embedded_graphics::{
        mono_font::{MonoTextStyle, ascii::FONT_10X20},
        text::Text,
    };
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    type Transfers = Rc<RefCell<Vec<(bool, Vec<u8>)>>>;
    struct Pin(Rc<Cell<bool>>);
    impl embedded_hal::digital::ErrorType for Pin {
        type Error = Infallible;
    }
    impl OutputPin for Pin {
        fn set_low(&mut self) -> Result<(), Self::Error> {
            self.0.set(false);
            Ok(())
        }
        fn set_high(&mut self) -> Result<(), Self::Error> {
            self.0.set(true);
            Ok(())
        }
    }
    struct Busy(bool);
    impl embedded_hal::digital::ErrorType for Busy {
        type Error = Infallible;
    }
    impl InputPin for Busy {
        fn is_high(&mut self) -> Result<bool, Self::Error> {
            Ok(self.0)
        }
        fn is_low(&mut self) -> Result<bool, Self::Error> {
            Ok(!self.0)
        }
    }
    struct Bus {
        dc: Rc<Cell<bool>>,
        transfers: Transfers,
        fail: bool,
    }
    impl embedded_hal::spi::ErrorType for Bus {
        type Error = embedded_hal::spi::ErrorKind;
    }
    impl SpiBus for Bus {
        fn write(&mut self, data: &[u8]) -> Result<(), Self::Error> {
            if self.fail {
                return Err(embedded_hal::spi::ErrorKind::Other);
            }
            self.transfers
                .borrow_mut()
                .push((self.dc.get(), data.to_vec()));
            Ok(())
        }
        fn flush(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }
        fn read(&mut self, data: &mut [u8]) -> Result<(), Self::Error> {
            data.fill(0);
            Ok(())
        }
        fn transfer(&mut self, _: &mut [u8], _: &[u8]) -> Result<(), Self::Error> {
            unreachable!()
        }
        fn transfer_in_place(&mut self, _: &mut [u8]) -> Result<(), Self::Error> {
            unreachable!()
        }
    }
    struct NoDelay;
    impl DelayNs for NoDelay {
        fn delay_ns(&mut self, _: u32) {}
    }

    #[derive(Default)]
    struct RecordingDelay {
        elapsed_ns: u64,
    }
    impl DelayNs for RecordingDelay {
        fn delay_ns(&mut self, ns: u32) {
            self.elapsed_ns += u64::from(ns);
        }
    }

    #[test]
    fn text_contains_red_pixels_within_landscape_frame() {
        let mut canvas = Canvas::new();
        Text::new(
            "Hello, Rust!",
            Point::new(15, 60),
            MonoTextStyle::new(&FONT_10X20, Color::Red),
        )
        .draw(&mut canvas)
        .unwrap();
        assert_eq!(canvas.size(), Size::new(212, 104));
        assert_eq!(canvas.red.len(), 2756);
        assert_eq!(canvas.red.iter().map(|b| b.count_zeros()).sum::<u32>(), 374);
        assert!(canvas.black.iter().all(|byte| *byte == 0xFF));
    }

    #[test]
    fn black_text_uses_only_the_black_plane() {
        let mut canvas = Canvas::new();
        Text::new(
            "Hello, Rust!",
            Point::new(15, 60),
            MonoTextStyle::new(&FONT_10X20, Color::Black),
        )
        .draw(&mut canvas)
        .unwrap();
        assert_eq!(
            canvas.black.iter().map(|b| b.count_zeros()).sum::<u32>(),
            374
        );
        assert!(canvas.red.iter().all(|byte| *byte == 0xFF));
    }

    #[test]
    fn background_fills_both_planes_and_erases_previous_content() {
        let mut canvas = Canvas::new();
        for (color, black, red) in [
            (Color::Black, 0x00, 0xFF),
            (Color::Red, 0xFF, 0x00),
            (Color::White, 0xFF, 0xFF),
        ] {
            canvas.set_background(color);
            assert!(canvas.black.iter().all(|byte| *byte == black));
            assert!(canvas.red.iter().all(|byte| *byte == red));
            // Add a different pigment so the next fill must erase it.
            canvas
                .draw_iter([
                    Pixel(Point::new(0, 0), Color::Black),
                    Pixel(Point::new(1, 0), Color::Red),
                ])
                .unwrap();
        }
        canvas.clear(Color::White).unwrap();
        assert!(
            canvas
                .black
                .iter()
                .chain(&canvas.red)
                .all(|byte| *byte == 0xFF)
        );
    }

    #[test]
    fn red_text_replaces_black_background_only_in_glyphs() {
        let mut canvas = Canvas::new();
        canvas.set_background(Color::Black);
        Text::new(
            "Hello, Rust!",
            Point::new(15, 60),
            MonoTextStyle::new(&FONT_10X20, Color::Red),
        )
        .draw(&mut canvas)
        .unwrap();
        let red_pixels: u32 = canvas.red.iter().map(|byte| byte.count_zeros()).sum();
        let black_pixels: u32 = canvas.black.iter().map(|byte| byte.count_zeros()).sum();
        assert_eq!(red_pixels, 374);
        assert_eq!(black_pixels + red_pixels, (WIDTH * HEIGHT) as u32);
        // Every pixel has exactly one pigment; there are no white holes or overlaps.
        for (&black, &red) in canvas.black.iter().zip(&canvas.red) {
            assert_eq!(black ^ red, 0xFF);
        }
    }

    #[test]
    fn long_text_clips_without_changing_pixels_outside_its_rows() {
        let mut canvas = Canvas::new();
        canvas.set_background(Color::Black);
        Text::new(
            "Hallo Hans-Peter! Dieser Text passt nicht auf eine Zeile.",
            Point::new(10, 60),
            MonoTextStyle::new(&FONT_10X20, Color::Red),
        )
        .draw(&mut canvas)
        .unwrap();
        assert!(canvas.red.iter().any(|byte| *byte != 0xFF));
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let index = y * ROW_BYTES + x / 8;
                let mask = 0x80 >> (x % 8);
                // Red glyphs only replace black pixels, never set both pigments.
                assert_ne!(canvas.black[index] & mask, canvas.red[index] & mask);
                // Native x maps to landscape y = 103-x; font height is 20.
                if !(40..=60).contains(&(103 - x)) {
                    assert_eq!(canvas.black[index] & mask, 0);
                    assert_eq!(canvas.red[index] & mask, mask);
                }
            }
        }
    }

    #[test]
    fn displayed_qr_decodes_to_the_exact_url() {
        const URL: &str = "https://www.hp-weidinger.at/";
        let mut canvas = Canvas::new();
        canvas.set_background(Color::Black);
        let size = canvas.draw_qr_code(URL, Point::new(130, 10), 2).unwrap();
        assert!(size.width <= 82 && size.height <= 94);
        // Decode the native portrait framebuffer, including the driver's rotation,
        // with an independent QR decoder rather than the generator itself.
        let image: Vec<u8> = (0..WIDTH * HEIGHT)
            .map(|pixel| {
                if canvas.black[pixel / 8] & (0x80 >> (pixel % 8)) != 0 {
                    255
                } else {
                    0
                }
            })
            .collect();
        let mut decoder = quircs::Quirc::default();
        let payloads: Vec<Vec<u8>> = decoder
            .identify(WIDTH, HEIGHT, &image)
            .map(|code| code.unwrap().decode().unwrap().payload)
            .collect();
        assert_eq!(payloads, vec![URL.as_bytes().to_vec()]);
    }

    #[test]
    fn qr_quiet_zone_is_white_even_on_a_red_background() {
        let mut canvas = Canvas::new();
        canvas.set_background(Color::Red);
        let origin = Point::new(130, 10);
        let size = canvas
            .draw_qr_code("https://www.hp-weidinger.at/", origin, 2)
            .unwrap();
        for y in 0..size.height as usize {
            for x in 0..size.width as usize {
                let native_x = WIDTH - 1 - (origin.y as usize + y);
                let native_y = origin.x as usize + x;
                let index = native_y * ROW_BYTES + native_x / 8;
                let mask = 0x80 >> (native_x % 8);
                assert_ne!(canvas.red[index] & mask, 0); // No red inside the QR patch.
                if x < 8 || y < 8 || x >= size.width as usize - 8 || y >= size.height as usize - 8 {
                    assert_ne!(canvas.black[index] & mask, 0); // Four white modules.
                }
            }
        }
        assert_eq!(canvas.red[0], 0); // Background outside the patch remains red.
    }

    #[test]
    fn invalid_qr_layout_or_payload_leaves_canvas_unchanged() {
        let mut canvas = Canvas::new();
        let before_black = canvas.black;
        let before_red = canvas.red;
        assert_eq!(
            canvas.draw_qr_code("test", Point::zero(), 0),
            Err(QrError::DoesNotFit)
        );
        assert_eq!(
            canvas.draw_qr_code("test", Point::new(200, 100), 2),
            Err(QrError::DoesNotFit)
        );
        assert_eq!(
            canvas.draw_qr_code(&"x".repeat(500), Point::zero(), 2),
            Err(QrError::DataTooLong)
        );
        assert_eq!(canvas.black, before_black);
        assert_eq!(canvas.red, before_red);
    }

    #[test]
    fn overwriting_colors_clears_the_previous_pigment() {
        let mut canvas = Canvas::new();
        let point = Point::new(0, 0);
        for color in [Color::Black, Color::Red, Color::Black, Color::White] {
            canvas.draw_iter([Pixel(point, color)]).unwrap();
            assert_eq!(canvas.black[12] & 1 == 0, color == Color::Black);
            assert_eq!(canvas.red[12] & 1 == 0, color == Color::Red);
        }
        assert!(
            canvas
                .black
                .iter()
                .chain(&canvas.red)
                .all(|byte| *byte == 0xFF)
        );
    }

    #[test]
    fn pixel_rotation_and_clipping_do_not_corrupt_other_pixels() {
        let mut canvas = Canvas::new();
        canvas
            .draw_iter([
                Pixel(Point::new(0, 0), Color::Red),
                Pixel(Point::new(-1, 0), Color::Red),
                Pixel(Point::new(212, 0), Color::Red),
                Pixel(Point::new(0, 104), Color::Red),
            ])
            .unwrap();
        assert_eq!(canvas.red[12], 0xFE); // Native x=103, y=0.
        assert_eq!(canvas.red.iter().map(|b| b.count_zeros()).sum::<u32>(), 1);
        canvas
            .draw_iter([Pixel(Point::new(0, 0), Color::White)])
            .unwrap();
        assert!(canvas.red.iter().all(|byte| *byte == 0xFF));
    }

    #[test]
    fn busy_timeout_does_not_drop_frame_and_remains_reported() {
        let dc = Rc::new(Cell::new(true));
        let transfers: Transfers = Rc::new(RefCell::new(Vec::new()));
        let bus = Bus {
            dc: dc.clone(),
            transfers: transfers.clone(),
            fail: false,
        };
        let mut panel = Panel::new(bus, Pin(Rc::new(Cell::new(true))), Pin(dc), Busy(false));
        let mut delay = RecordingDelay::default();
        panel.initialize(&mut delay).unwrap();
        // Regression: stuck BUSY must not delay the frame upload for 60 seconds.
        assert!(delay.elapsed_ns < 2_000_000_000);
        let mut canvas = Canvas::new();
        canvas
            .draw_iter([
                Pixel(Point::new(0, 0), Color::Red),
                Pixel(Point::new(1, 0), Color::Black),
            ])
            .unwrap();
        let report = panel.show(&canvas, &mut delay).unwrap();
        // Preserve the 60-second refresh budget while bounding other stages.
        assert!(delay.elapsed_ns >= 60_000_000_000);
        assert!(delay.elapsed_ns < 65_000_000_000);
        assert!(!report.power_on_ready && !report.refresh_ready && !report.power_off_ready);
        let data = transfers.borrow();
        let commands: Vec<u8> = data
            .iter()
            .filter(|(is_data, _)| !is_data)
            .map(|(_, b)| b[0])
            .collect();
        assert!(
            commands
                .windows(5)
                .any(|window| window == [0x10, 0x13, 0x92, 0x12, 0x02])
        );
        let red_command = data
            .iter()
            .rposition(|(is_data, bytes)| !is_data && bytes == &[0x13])
            .unwrap();
        let uploaded: Vec<u8> = data[red_command + 1..]
            .iter()
            .take_while(|(is_data, _)| *is_data)
            .flat_map(|(_, bytes)| bytes.iter().copied())
            .collect();
        assert_eq!(uploaded.as_slice(), &canvas.red);
        let black_command = data
            .iter()
            .rposition(|(is_data, bytes)| !is_data && bytes == &[0x10])
            .unwrap();
        let uploaded_black: Vec<u8> = data[black_command + 1..]
            .iter()
            .take_while(|(is_data, _)| *is_data)
            .flat_map(|(_, bytes)| bytes.iter().copied())
            .collect();
        assert_eq!(uploaded_black.as_slice(), &canvas.black);
        assert_eq!(
            commands.iter().filter(|command| **command == 0x90).count(),
            2
        );
    }

    #[test]
    fn ready_panel_does_not_wait_for_timeout_budgets() {
        let dc = Rc::new(Cell::new(true));
        let bus = Bus {
            dc: dc.clone(),
            transfers: Rc::new(RefCell::new(Vec::new())),
            fail: false,
        };
        let mut panel = Panel::new(bus, Pin(Rc::new(Cell::new(true))), Pin(dc), Busy(true));
        let mut delay = RecordingDelay::default();
        panel.initialize(&mut delay).unwrap();
        let report = panel.show(&Canvas::new(), &mut delay).unwrap();
        assert!(report.power_on_ready && report.refresh_ready && report.power_off_ready);
        assert!(delay.elapsed_ns < 1_000_000_000);
    }

    #[test]
    fn spi_errors_still_abort_initialization() {
        let dc = Rc::new(Cell::new(true));
        let bus = Bus {
            dc: dc.clone(),
            transfers: Rc::new(RefCell::new(Vec::new())),
            fail: true,
        };
        let mut panel = Panel::new(bus, Pin(Rc::new(Cell::new(true))), Pin(dc), Busy(true));
        assert!(matches!(panel.initialize(&mut NoDelay), Err(Error::Spi)));
    }
}
