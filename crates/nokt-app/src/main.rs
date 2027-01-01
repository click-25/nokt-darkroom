//! L5 (`nokt-app`): Thin Slint desktop shell with shared `wgpu` zero-copy canvas,
//! live GPU histogram, live GPU tone curve plot, parametric local masking, and Before/After split.
//!
//! Engineering red lines:
//! - Strictly zero business logic, file decoding, or color math in this crate.
//! - Shares the exact `wgpu::Device` and `wgpu::Queue` with Slint via `require_wgpu_30`.
//! - Imports preview canvas, GPU histogram, and GPU curve plot textures via
//!   `slint::Image::try_from(wgpu::Texture)` with zero per-frame allocation and zero CPU readback.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod slint_ui {
    // Auto-generated Slint UI bindings only (zero hand-written code in this module).
    #![allow(
        clippy::all,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::todo,
        clippy::unimplemented
    )]
    slint::include_modules!();
}

mod shell;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    shell::run()
}
