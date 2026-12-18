#!/bin/sh
# Run from the project root. Requires Rust installed through rustup.
set -eu
rustup target add riscv32imc-unknown-none-elf
cargo install espflash --version 4.5.0 --locked
cargo build --release --example esp32c3 --locked
