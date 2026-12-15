// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0
/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Sovereign Browser feasibility spike: render one URL with Servo through
//! SWGL (WebRender's CPU OpenGL) and write the pixels to a PPM file. No
//! surfman connection, no EGL, no GPU: what a static Popcorn binary has.
//!
//! Usage: sovereign-spike URL OUT.ppm [WIDTH HEIGHT]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use image::RgbaImage;
use paint_api::rendering_context::{Error, RenderingContext};
use servo::{
    EventLoopWaker, LoadStatus, Preferences, ServoBuilder, WebView, WebViewBuilder, WebViewDelegate,
};
use webrender_api::units::DeviceIntRect;

/// A `RenderingContext` over an SWGL context and its default framebuffer.
struct SwglRenderingContext {
    ctx: swgl::Context,
    gl: Rc<dyn gleam::gl::Gl>,
    size: Cell<PhysicalSize<u32>>,
}

impl SwglRenderingContext {
    fn new(size: PhysicalSize<u32>) -> Self {
        let ctx = swgl::Context::create();
        ctx.make_current();
        // A null buffer: SWGL allocates the default framebuffer itself.
        ctx.init_default_framebuffer(0, 0, size.width as i32, size.height as i32, 0, std::ptr::null_mut());
        Self { ctx, gl: Rc::new(ctx), size: Cell::new(size) }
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
        // GL rows run bottom-up.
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
        // Only Servo's offscreen wrapper and servoshell's GUI use glow.
        unimplemented!("no glow context over SWGL in the spike")
    }
}

#[derive(Clone)]
struct Waker(Arc<AtomicBool>);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Delegate {
    complete: Cell<bool>,
    frames: Cell<u32>,
    console: RefCell<Vec<String>>,
}

impl WebViewDelegate for Delegate {
    fn notify_load_status_changed(&self, _webview: WebView, status: LoadStatus) {
        if status == LoadStatus::Complete {
            self.complete.set(true);
        }
    }

    fn notify_new_frame_ready(&self, webview: WebView) {
        self.frames.set(self.frames.get() + 1);
        webview.paint();
    }

    fn show_console_message(&self, _webview: WebView, _level: servo::ConsoleLogLevel, message: String) {
        self.console.borrow_mut().push(message);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: sovereign-spike URL OUT.ppm [WIDTH HEIGHT]");
        std::process::exit(2);
    }
    let url = url::Url::parse(&args[1]).expect("URL");
    let (w, h) = match (args.get(3), args.get(4)) {
        (Some(w), Some(h)) => (w.parse().expect("width"), h.parse().expect("height")),
        _ => (800u32, 600u32),
    };
    let started = Instant::now();
    // Pure-Rust TLS, as Sovereign OS uses (no aws-lc-rs C).
    rustls_rustcrypto::provider().install_default().expect("install the RustCrypto TLS provider");

    let rendering_context = Rc::new(SwglRenderingContext::new(PhysicalSize::new(w, h)));
    let mut prefs = Preferences::default();
    prefs.network_http_proxy_uri = String::new();
    prefs.network_https_proxy_uri = String::new();
    let servo = ServoBuilder::default()
        .preferences(prefs)
        .event_loop_waker(Box::new(Waker(Arc::new(AtomicBool::new(false)))))
        .build();
    let delegate = Rc::new(Delegate::default());
    let webview = WebViewBuilder::new(&servo, rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();

    let deadline = Instant::now() + Duration::from_secs(60);
    while !delegate.complete.get() && Instant::now() < deadline {
        servo.spin_event_loop();
        std::thread::sleep(Duration::from_millis(2));
    }
    let shot: Rc<RefCell<Option<Result<RgbaImage, String>>>> = Rc::default();
    let s = shot.clone();
    webview.take_screenshot(None, move |r| *s.borrow_mut() = Some(r.map_err(|e| format!("{e:?}"))));
    while shot.borrow().is_none() && Instant::now() < deadline {
        servo.spin_event_loop();
        std::thread::sleep(Duration::from_millis(2));
    }
    let img = match shot.borrow_mut().take() {
        Some(Ok(img)) => img,
        Some(Err(e)) => panic!("screenshot failed: {e}"),
        None => panic!("timed out (load complete: {})", delegate.complete.get()),
    };
    let mut ppm = format!("P6\n{} {}\n255\n", img.width(), img.height()).into_bytes();
    for p in img.pixels() {
        ppm.extend_from_slice(&p.0[..3]);
    }
    std::fs::write(&args[2], ppm).expect("write");
    println!(
        "spike: {}x{} in {:.2}s, {} frames, renderer {:?}, console {:?}",
        img.width(),
        img.height(),
        started.elapsed().as_secs_f64(),
        delegate.frames.get(),
        rendering_context.gl.get_string(gleam::gl::RENDERER),
        delegate.console.borrow()
    );
}
