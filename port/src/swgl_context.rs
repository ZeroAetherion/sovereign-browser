// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0
/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A Servo `RenderingContext` over SWGL, WebRender's CPU implementation of
//! OpenGL: no EGL, no GPU, no shared libraries, which is what a static
//! binary on Aetherion has. Frames are read back into the window's surface.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use dpi::PhysicalSize;
use image::RgbaImage;
use paint_api::rendering_context::{Error, RenderingContext};
use webrender_api::units::DeviceIntRect;

/// An SWGL context and its default framebuffer.
pub struct SwglRenderingContext {
    ctx: swgl::Context,
    gl: Rc<dyn gleam::gl::Gl>,
    size: Cell<PhysicalSize<u32>>,
}

impl SwglRenderingContext {
    /// A context drawing `size` pixels.
    pub fn new(size: PhysicalSize<u32>) -> Self {
        let ctx = swgl::Context::create();
        ctx.make_current();
        // A null buffer: SWGL allocates the default framebuffer itself.
        ctx.init_default_framebuffer(0, 0, size.width as i32, size.height as i32, 0, std::ptr::null_mut());
        Self { ctx, gl: Rc::new(ctx), size: Cell::new(size) }
    }

    /// Copy the framebuffer into `out` as XRGB rows (top row first);
    /// `out` is `width` x `height`. Returns whether the sizes matched.
    pub fn read_xrgb(&self, out: &mut [u32], width: u32, height: u32) -> bool {
        let size = self.size.get();
        if size.width != width || size.height != height || out.len() != (width * height) as usize {
            return false;
        }
        self.ctx.make_current();
        self.gl.bind_framebuffer(gleam::gl::FRAMEBUFFER, 0);
        let px = self.gl.read_pixels(0, 0, width as i32, height as i32, gleam::gl::RGBA, gleam::gl::UNSIGNED_BYTE);
        let row = width as usize * 4;
        // GL rows run bottom-up.
        for (y, dst) in out.chunks_exact_mut(width as usize).enumerate() {
            let src = &px[(height as usize - 1 - y) * row..][..row];
            for (d, s) in dst.iter_mut().zip(src.chunks_exact(4)) {
                *d = (u32::from(s[0]) << 16) | (u32::from(s[1]) << 8) | u32::from(s[2]);
            }
        }
        true
    }
}

impl RenderingContext for SwglRenderingContext {
    fn prepare_for_rendering(&self) {
        self.ctx.make_current();
        self.gl.bind_framebuffer(gleam::gl::FRAMEBUFFER, 0);
    }

    fn read_to_image(&self, r: DeviceIntRect) -> Option<RgbaImage> {
        self.ctx.make_current();
        self.gl.bind_framebuffer(gleam::gl::FRAMEBUFFER, 0);
        let (w, h) = (r.width(), r.height());
        let height = self.size.get().height as i32;
        let pixels = self.gl.read_pixels(r.min.x, height - r.max.y, w, h, gleam::gl::RGBA, gleam::gl::UNSIGNED_BYTE);
        let row = w as usize * 4;
        let mut flipped = Vec::with_capacity(pixels.len());
        for y in (0..h as usize).rev() {
            flipped.extend_from_slice(&pixels[y * row..(y + 1) * row]);
        }
        RgbaImage::from_raw(w as u32, h as u32, flipped)
    }

    fn size(&self) -> PhysicalSize<u32> {
        self.size.get()
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        self.ctx.make_current();
        self.ctx.init_default_framebuffer(0, 0, size.width as i32, size.height as i32, 0, std::ptr::null_mut());
        self.size.set(size);
    }

    fn present(&self) {}

    fn make_current(&self) -> Result<(), Error> {
        self.ctx.make_current();
        Ok(())
    }

    fn gleam_gl_api(&self) -> Rc<dyn gleam::gl::Gl> {
        self.gl.clone()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        // Only Servo's offscreen wrapper, WebGL and servoshell's GUI use
        // glow; none is used here (WebGL is off).
        unimplemented!("no glow context over SWGL")
    }
}
