// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `gputest` — a check of the `gpu` service that runs inside Veda, on
//! QEMU's GPU (`drivervm-gpu-contexts.vts`): contexts are apart from each
//! other, so whatever one client sends, the others go on drawing.
//!
//! On that GPU, OpenGL on the host carries out what a context sends, and
//! once it has refused a command, the host does nothing more for whoever
//! sent it. A context draws; another sends what OpenGL refuses; then the
//! first draws again, and so does a new one. Each drawing is read back, and
//! the last line logged is `gputest: PASS`, or `gputest: FAIL` and why.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use gl::veda::{GpuTransport, NoGpu};
use gl::virgl::{ResourceArgs, Transport};
use runtime::println;
use runtime::time::Duration;

runtime::entry!(main);

/// What the renderer is asked for, in virgl's numbers (`virgl_protocol.h`).
mod virgl {
    pub const CREATE_OBJECT: u32 = 1;
    pub const SET_FRAMEBUFFER: u32 = 5;
    pub const CLEAR: u32 = 7;
    pub const BEGIN_QUERY: u32 = 19;
    pub const COPY_TRANSFER: u32 = 45;

    /// Kinds of object, in a command's second byte.
    pub const SURFACE: u32 = 8 << 8;
    pub const QUERY: u32 = 9 << 8;

    pub const TARGET_BUFFER: u32 = 0;
    pub const TARGET_2D: u32 = 2;
    pub const R8_UNORM: u32 = 64;
    pub const R8G8B8A8_UNORM: u32 = 67;
    pub const BIND_RENDER_TARGET: u32 = 1 << 1;
    pub const BIND_CUSTOM: u32 = 1 << 17;
    pub const BIND_STAGING: u32 = 1 << 19;

    /// The first colour buffer, to clear.
    pub const COLOR0: u32 = 1 << 2;
    /// A transfer from an image into shared memory, done when it returns.
    pub const FROM_IMAGE: u32 = 3;
    pub const ANY_SAMPLES_PASSED: u32 = 1;
}

/// The image's width and height.
const SIDE: u32 = 4;
const IMAGE_BYTES: usize = (SIDE * SIDE * 4) as usize;
/// A query's result, in shared memory after the image's copy.
const RESULT_BYTES: usize = 16;

type Pixel = [u8; 4];
const RED: Pixel = [255, 0, 0, 255];
const GREEN: Pixel = [0, 255, 0, 255];
const BLUE: Pixel = [0, 0, 255, 255];

/// A context with an image it draws into.
struct Canvas {
    gpu: GpuTransport,
    image: u32,
    /// The shared memory the image is copied into.
    copy: u32,
}

impl Canvas {
    fn new() -> Result<Canvas, &'static str> {
        let mut gpu = connect()?;
        let one = ResourceArgs { width: 1, height: 1, depth: 1, array_size: 1, ..ResourceArgs::default() };
        let image = ResourceArgs {
            target: virgl::TARGET_2D,
            format: virgl::R8G8B8A8_UNORM,
            bind: virgl::BIND_RENDER_TARGET,
            width: SIDE,
            height: SIDE,
            ..one
        };
        let copy = ResourceArgs {
            target: virgl::TARGET_BUFFER,
            format: virgl::R8_UNORM,
            bind: virgl::BIND_STAGING,
            width: IMAGE_BYTES as u32,
            ..one
        };
        let image = gpu.create_resource(&image, None).map_err(|_| "no image")?;
        let copy = gpu.create_resource(&copy, Some(0..IMAGE_BYTES)).map_err(|_| "no memory for the image's copy")?;
        let mut canvas = Canvas { gpu, image, copy };
        let surface = 1;
        canvas.send(&[
            (virgl::CREATE_OBJECT | virgl::SURFACE, &[surface, image, virgl::R8G8B8A8_UNORM, 0, 0]),
            (virgl::SET_FRAMEBUFFER, &[1, 0, surface]),
        ])?;
        Ok(canvas)
    }

    /// Submits commands, each with the words that follow its first one.
    fn send(&mut self, commands: &[(u32, &[u32])]) -> Result<(), &'static str> {
        let mut words = Vec::new();
        for (command, rest) in commands {
            words.push(command | (rest.len() as u32) << 16);
            words.extend_from_slice(rest);
        }
        self.gpu.submit(&words).map_err(|_| "the renderer refused commands")
    }

    /// Fills the image with `color` and reads it back: whether it is there.
    fn draws(&mut self, color: Pixel) -> Result<bool, &'static str> {
        let [r, g, b, a] = color.map(|v| (f32::from(v) / 255.0).to_bits());
        let row = SIDE * 4;
        let (image, copy) = (self.image, self.copy);
        self.send(&[
            (virgl::CLEAR, &[virgl::COLOR0, r, g, b, a, 0, 0, 0]),
            (virgl::COPY_TRANSFER, &[image, 0, 0, row, row * SIDE, 0, 0, 0, SIDE, SIDE, 1, copy, 0, virgl::FROM_IMAGE]),
        ])?;
        let (shared, _) = self.gpu.shared();
        // SAFETY: the shared memory is live while the context is, and holds
        // the copy, which `create_resource` checked; the renderer, whose
        // transfer is done, writes there at this context's commands alone.
        let pixels = unsafe { shared.cast::<[Pixel; (SIDE * SIDE) as usize]>().read_volatile() };
        Ok(pixels == [color; (SIDE * SIDE) as usize])
    }

    /// Sends what OpenGL refuses: a second occlusion query begun while one
    /// runs. The GPUs' own drivers count for any number at once, so the
    /// renderer passes it on; `gl` never sends it.
    fn begin_two_queries(&mut self) -> Result<(), &'static str> {
        let results = ResourceArgs {
            target: virgl::TARGET_BUFFER,
            format: virgl::R8_UNORM,
            bind: virgl::BIND_CUSTOM,
            width: 2 * RESULT_BYTES as u32,
            height: 1,
            depth: 1,
            array_size: 1,
            ..ResourceArgs::default()
        };
        let backing = IMAGE_BYTES..IMAGE_BYTES + 2 * RESULT_BYTES;
        let results =
            self.gpu.create_resource(&results, Some(backing)).map_err(|_| "no memory for queries' results")?;
        let (first, second) = (2, 3);
        self.send(&[
            (virgl::CREATE_OBJECT | virgl::QUERY, &[first, virgl::ANY_SAMPLES_PASSED, 0, results]),
            (virgl::CREATE_OBJECT | virgl::QUERY, &[second, virgl::ANY_SAMPLES_PASSED, RESULT_BYTES as u32, results]),
            (virgl::BEGIN_QUERY, &[first]),
            (virgl::BEGIN_QUERY, &[second]),
        ])
    }
}

/// A context of the renderer's, which may still be starting.
fn connect() -> Result<GpuTransport, &'static str> {
    for _ in 0..600 {
        match GpuTransport::connect() {
            Ok(gpu) => return Ok(gpu),
            Err(NoGpu::NoService) => runtime::time::sleep(Duration::from_millis(100)),
            Err(e) => {
                println!("gputest: {e}");
                return Err("the renderer gave no context");
            }
        }
    }
    Err("there is no GPU")
}

fn check() -> Result<(), &'static str> {
    let mut first = Canvas::new()?;
    if !first.draws(RED)? {
        return Err("a context draws nothing");
    }
    let mut refused = Canvas::new()?;
    refused.begin_two_queries()?;
    if refused.draws(RED)? {
        return Err("the host refused nothing, so this shows nothing");
    }
    if !first.draws(GREEN)? {
        return Err("a context draws nothing more once the host has refused another's commands");
    }
    if !Canvas::new()?.draws(BLUE)? {
        return Err("a new context draws nothing once the host has refused another's commands");
    }
    Ok(())
}

fn main() -> i32 {
    match check() {
        Ok(()) => {
            println!("gputest: PASS");
            0
        }
        Err(why) => {
            println!("gputest: FAIL ({why})");
            1
        }
    }
}
