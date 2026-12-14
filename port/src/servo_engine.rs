/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Servo as a [`WebEngine`]: one `WebView` rendered by SWGL into memory,
//! driven on the shell's thread.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use dpi::PhysicalSize;
use paint_api::rendering_context::RenderingContext;
use servo::{
    ConsoleLogLevel, EventLoopWaker, InputEvent, KeyboardEvent, LoadStatus, MouseButton, MouseButtonAction,
    MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent, Servo, WebView, WebViewBuilder, WebViewDelegate,
    WheelDelta, WheelEvent, WheelMode,
};
use sovereign_browser_shell::app::Waker;
use sovereign_browser_shell::engine::{Button, Input, Notice, WebEngine};
use sovereign_browser_shell::sovereign_gfx::Image;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::keys;
use crate::swgl_context::SwglRenderingContext;

/// Pixels per wheel detent.
const LINE: f64 = 48.0;

/// Wakes the shell's loop from Servo's threads.
#[derive(Clone)]
pub struct ServoWaker(pub Waker);

impl EventLoopWaker for ServoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        self.0.wake();
    }
}

/// What the `WebView` reported since the last pump.
#[derive(Default)]
struct Delegate {
    notices: RefCell<Vec<Notice>>,
    frame: Cell<bool>,
    animating: Cell<bool>,
}

impl WebViewDelegate for Delegate {
    fn notify_url_changed(&self, _webview: WebView, url: Url) {
        self.notices.borrow_mut().push(Notice::Url(url.to_string()));
    }

    fn notify_page_title_changed(&self, _webview: WebView, title: Option<String>) {
        self.notices.borrow_mut().push(Notice::Title(title));
    }

    fn notify_status_text_changed(&self, _webview: WebView, status: Option<String>) {
        self.notices.borrow_mut().push(Notice::Status(status));
    }

    fn notify_animating_changed(&self, _webview: WebView, animating: bool) {
        self.animating.set(animating);
    }

    fn notify_load_status_changed(&self, _webview: WebView, status: LoadStatus) {
        match status {
            LoadStatus::Started => self.notices.borrow_mut().push(Notice::Loading(true)),
            LoadStatus::Complete => self.notices.borrow_mut().push(Notice::Loading(false)),
            _ => {}
        }
    }

    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
        self.frame.set(true);
    }

    fn notify_history_changed(&self, _webview: WebView, entries: Vec<Url>, current: usize) {
        self.notices.borrow_mut().push(Notice::History { back: current > 0, forward: current + 1 < entries.len() });
    }

    fn notify_crashed(&self, _webview: WebView, reason: String, _backtrace: Option<String>) {
        self.notices.borrow_mut().push(Notice::Failed(format!("the page crashed: {reason}")));
    }

    fn show_console_message(&self, _webview: WebView, level: ConsoleLogLevel, message: String) {
        self.notices.borrow_mut().push(Notice::Console(format!("{level:?}: {message}")));
    }
}

/// Servo with one `WebView`.
pub struct ServoEngine {
    servo: Servo,
    ctx: Rc<SwglRenderingContext>,
    delegate: Rc<Delegate>,
    webview: Option<WebView>,
    size: (u32, u32),
    pointer: DevicePoint,
    loading: bool,
    /// A load asked for before the first resize.
    pending: Option<Url>,
    /// `SOVEREIGN_BROWSER_DEBUG` is set: print what Servo reports.
    debug: bool,
}

impl ServoEngine {
    /// An engine around a built `servo`.
    pub fn new(servo: Servo) -> Self {
        Self {
            servo,
            ctx: Rc::new(SwglRenderingContext::new(PhysicalSize::new(1, 1))),
            delegate: Rc::new(Delegate::default()),
            webview: None,
            size: (1, 1),
            pointer: DevicePoint::new(0.0, 0.0),
            loading: false,
            pending: None,
            debug: std::env::var_os("SOVEREIGN_BROWSER_DEBUG").is_some(),
        }
    }

    fn event(&self, ev: InputEvent) {
        if let Some(w) = &self.webview {
            w.notify_input_event(ev);
        }
    }

    fn point(x: i32, y: i32) -> DevicePoint {
        DevicePoint::new(x as f32, y as f32)
    }
}

impl WebEngine for ServoEngine {
    fn name(&self) -> &'static str {
        "servo"
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.size = (width.max(1), height.max(1));
        let size = PhysicalSize::new(self.size.0, self.size.1);
        match &self.webview {
            Some(w) => w.resize(size),
            None => self.ctx.resize(size),
        }
        if let Some(url) = self.pending.take() {
            self.load(url.as_str());
        }
    }

    fn load(&mut self, url: &str) {
        let url = match Url::parse(url) {
            Ok(u) => u,
            Err(e) => {
                self.delegate.notices.borrow_mut().push(Notice::Failed(format!("{url}: {e}")));
                return;
            }
        };
        if self.size == (1, 1) {
            self.pending = Some(url);
            return;
        }
        match &self.webview {
            Some(w) => w.load(url),
            None => {
                let w =
                    WebViewBuilder::new(&self.servo, self.ctx.clone()).delegate(self.delegate.clone()).url(url).build();
                w.show();
                w.set_focused(true);
                self.webview = Some(w);
            }
        }
    }

    fn reload(&mut self) {
        if let Some(w) = &self.webview {
            w.reload();
        }
    }

    fn back(&mut self) {
        if let Some(w) = &self.webview {
            w.go_back(1);
        }
    }

    fn forward(&mut self) {
        if let Some(w) = &self.webview {
            w.go_forward(1);
        }
    }

    fn set_focused(&mut self, focused: bool) {
        if let Some(w) = &self.webview {
            w.set_focused(focused);
        }
    }

    fn input(&mut self, input: Input) {
        match input {
            Input::Key { code, ch, mods, pressed, repeat } => {
                let ev = KeyboardEvent::new_without_event(
                    keys::state(pressed),
                    keys::key(code, ch),
                    keys::code(code),
                    keys::location(code),
                    keys::modifiers(mods),
                    repeat,
                    false,
                );
                self.event(InputEvent::Keyboard(ev));
            }
            Input::Move { x, y } => {
                self.pointer = Self::point(x, y);
                self.event(InputEvent::MouseMove(MouseMoveEvent::new(self.pointer.into())));
            }
            Input::Button { x, y, button, pressed } => {
                self.pointer = Self::point(x, y);
                let button = match button {
                    Button::Left => MouseButton::Primary,
                    Button::Middle => MouseButton::Auxiliary,
                    Button::Right => MouseButton::Secondary,
                };
                let action = if pressed { MouseButtonAction::Down } else { MouseButtonAction::Up };
                self.event(InputEvent::MouseButton(MouseButtonEvent::new(action, button, self.pointer.into())));
            }
            Input::Scroll { x, y, delta } => {
                self.pointer = Self::point(x, y);
                let delta = WheelDelta { x: 0.0, y: f64::from(delta) * LINE, z: 0.0, mode: WheelMode::DeltaPixel };
                self.event(InputEvent::Wheel(WheelEvent::new(delta, self.pointer.into(), Default::default())));
            }
            Input::Leave => {
                self.event(InputEvent::MouseLeftViewport(MouseLeftViewportEvent {
                    focus_moving_to_another_iframe: false,
                }));
            }
        }
    }

    fn pump(&mut self) -> Vec<Notice> {
        self.servo.spin_event_loop();
        let mut out = std::mem::take(&mut *self.delegate.notices.borrow_mut());
        for n in &out {
            if let Notice::Loading(on) = n {
                self.loading = *on;
            }
        }
        if self.delegate.frame.get() {
            out.push(Notice::Frame);
        }
        if self.debug && !out.is_empty() {
            eprintln!("sovereign-browser: servo: {out:?}");
        }
        out
    }

    fn take_frame(&mut self, out: &mut Image) -> bool {
        if !self.delegate.frame.get() {
            return false;
        }
        let (w, h) = (out.width(), out.height());
        // Row by row into the image (it is the page area's size).
        let mut px = vec![0u32; (w * h) as usize];
        if !self.ctx.read_xrgb(&mut px, w, h) {
            return false;
        }
        self.delegate.frame.set(false);
        for (y, row) in px.chunks_exact(w as usize).enumerate() {
            out.row_mut(y as u32).copy_from_slice(row);
        }
        true
    }

    fn busy(&self) -> bool {
        self.loading || self.pending.is_some() || self.delegate.animating.get()
    }
}
