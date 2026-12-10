//! Minimal bit-banged I2C master on two rppal pins, with open-drain emulation.
//!
//! The pins are driven through /dev/gpiomem, which bypasses the kernel's GPIO
//! ownership: on the HyperPixel 2.1 Round, GPIO 10/11 are claimed by the kernel's
//! spi-gpio driver (panel init) but are physically shared with the touch I2C.
//! "Released" means input mode (the board's pull-ups pull the line high);
//! "low" means output mode with the output latch held low.

use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use rppal::gpio::{Bias, Gpio, IoPin, Mode};

const HALF_PERIOD: Duration = Duration::from_micros(5); // ~100 kHz
const STRETCH_TIMEOUT: Duration = Duration::from_millis(5);

pub struct BitBangI2c {
    sda: IoPin,
    scl: IoPin,
}

fn delay() {
    let start = Instant::now();
    while start.elapsed() < HALF_PERIOD {
        std::hint::spin_loop();
    }
}

impl BitBangI2c {
    pub fn new(gpio: &Gpio, sda: u8, scl: u8) -> Result<Self> {
        let mut sda = gpio.get(sda)?.into_io(Mode::Input);
        let mut scl = gpio.get(scl)?.into_io(Mode::Input);
        for pin in [&mut sda, &mut scl] {
            // On drop, put the pin back the way the kernel's spi-gpio driver left it.
            pin.set_reset_on_drop(true);
            pin.set_bias(Bias::PullUp);
            // Preload the output latch so switching to output mode drives low.
            pin.set_low();
        }
        Ok(Self { sda, scl })
    }

    /// Restore both lines to the idle (released) state. Called after every
    /// transaction so the pins never sit driven between reads.
    fn release_all(&mut self) {
        self.sda.set_mode(Mode::Input);
        self.scl.set_mode(Mode::Input);
    }

    fn sda_low(&mut self) {
        self.sda.set_low();
        self.sda.set_mode(Mode::Output);
    }

    fn sda_release(&mut self) {
        self.sda.set_mode(Mode::Input);
    }

    fn scl_low(&mut self) {
        self.scl.set_low();
        self.scl.set_mode(Mode::Output);
    }

    fn scl_release(&mut self) -> Result<()> {
        self.scl.set_mode(Mode::Input);
        let start = Instant::now();
        while self.scl.is_low() {
            if start.elapsed() > STRETCH_TIMEOUT {
                bail!("SCL held low (clock stretch timeout)");
            }
        }
        Ok(())
    }

    fn start(&mut self) -> Result<()> {
        self.sda_release();
        self.scl_release()?;
        delay();
        self.sda_low();
        delay();
        self.scl_low();
        delay();
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.sda_low();
        delay();
        self.scl_release()?;
        delay();
        self.sda_release();
        delay();
        Ok(())
    }

    /// Write one byte, returning whether the target ACKed.
    fn write_byte(&mut self, byte: u8) -> Result<bool> {
        for bit in (0..8).rev() {
            if byte & (1 << bit) != 0 {
                self.sda_release();
            } else {
                self.sda_low();
            }
            delay();
            self.scl_release()?;
            delay();
            self.scl_low();
        }
        self.sda_release();
        delay();
        self.scl_release()?;
        let ack = self.sda.is_low();
        delay();
        self.scl_low();
        Ok(ack)
    }

    fn read_byte(&mut self, ack: bool) -> Result<u8> {
        let mut byte = 0u8;
        self.sda_release();
        for _ in 0..8 {
            delay();
            self.scl_release()?;
            byte = (byte << 1) | u8::from(self.sda.is_high());
            delay();
            self.scl_low();
        }
        if ack {
            self.sda_low();
        } else {
            self.sda_release();
        }
        delay();
        self.scl_release()?;
        delay();
        self.scl_low();
        self.sda_release();
        Ok(byte)
    }

    /// Read `buf.len()` bytes starting at register `reg` of device `addr`.
    pub fn read_regs(&mut self, addr: u8, reg: u8, buf: &mut [u8]) -> Result<()> {
        let result = self.read_regs_inner(addr, reg, buf);
        if result.is_err() {
            let _ = self.stop();
        }
        self.release_all();
        result
    }

    fn read_regs_inner(&mut self, addr: u8, reg: u8, buf: &mut [u8]) -> Result<()> {
        self.start()?;
        if !self.write_byte(addr << 1)? {
            bail!("no ACK from 0x{addr:02x} (write)");
        }
        if !self.write_byte(reg)? {
            bail!("no ACK for register 0x{reg:02x}");
        }
        self.start()?; // repeated start
        if !self.write_byte((addr << 1) | 1)? {
            bail!("no ACK from 0x{addr:02x} (read)");
        }
        let last = buf.len().saturating_sub(1);
        for (i, b) in buf.iter_mut().enumerate() {
            *b = self.read_byte(i != last)?;
        }
        self.stop()
    }
}
