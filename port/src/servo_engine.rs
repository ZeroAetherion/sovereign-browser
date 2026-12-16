// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0
/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Servo as the browser's engines: one [`Servo`] ([`ServoHost`]) and a
//! `WebView` per awake tab ([`ServoEngine`]), each rendered by SWGL into
//! its own memory, all driven on the shell's thread.
//!
//! Every request a page makes passes [`WebViewDelegate::load_web_resource`]
//! first: the redirect of the sign-in Sovereign AI started in this tab
//! ([`WebEngine::expect_signin`]) is cancelled and handed to the shell
//! ([`Notice::Captured`]), which keeps it for Sovereign AI; a loopback
//! address loads only as the top-level page, never embedded in or posted
//! to by a web page ([`filter::loopback`]); and the browser's filter
//! cancels ads and trackers ([`filter::verdict`]).
//!
//! A page's request for a new window (`target="_blank"`, `window.open`)
//! becomes Servo's auxiliary `WebView`, so the new page keeps
//! `window.opener` (a sign-in popup reports back through it); the shell
//! adopts it as a tab ([`WebEngine::take_new_window`]). As browsers block
//! popups nobody asked for, one is allowed only within [`POPUP_GRACE`] of a
//! click or key in the tab, and each click or key allows one.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use paint_api::rendering_context::RenderingContext;
use servo::{
    ConsoleLogLevel, CreateNewWebViewRequest, EventLoopWaker, InputEvent, JSValue, KeyboardEvent, LoadStatus,
    MouseButton, MouseButtonAction,
    MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent, NavigationRequest, Servo, WebResourceLoad,
    WebResourceResponse, WebView, WebViewBuilder, WebViewDelegate, WheelDelta, WheelEvent, WheelMode,
};
use sovereign_browser_shell::app::Waker;
use sovereign_browser_shell::engine::{Button, EngineHost, Input, Notice, Page, WebEngine};
use sovereign_browser_shell::filter;
use sovereign_browser_shell::sovereign_bridge::{self as bridge, Redirect, loopback_redirect};
use sovereign_browser_shell::sovereign_gfx::Image;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::keys;
use crate::swgl_context::SwglRenderingContext;

/// Pixels per wheel detent.
const LINE: f64 = 48.0;
/// How long after a click or key in a tab its page may open a window (as
/// a browser's transient user activation).
pub const POPUP_GRACE: Duration = Duration::from_secs(5);

/// A window a page opened, until the shell takes it.
type Opened = (Rc<SwglRenderingContext>, Rc<Delegate>, WebView, (u32, u32));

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

/// The page's text and links, for the assistant (`WebEngine::extract`).
const EXTRACT: &str = r#"(function () {
  var b = document.body;
  var text = b ? (b.innerText || b.textContent || "") : "";
  var links = [];
  var as = document.querySelectorAll("a[href]");
  for (var i = 0; i < as.length && links.length < 100; i++) {
    links.push([(as[i].innerText || as[i].textContent || "").trim().slice(0, 200), String(as[i].href)]);
  }
  return { title: String(document.title || ""), url: String(location.href), text: text.slice(0, 200000), links: links };
})()"#;

/// What the `WebView` reported since the last pump.
#[derive(Default)]
struct Delegate {
    notices: RefCell<Vec<Notice>>,
    frame: Cell<bool>,
    animating: Cell<bool>,
    /// The page's address (third-party checks of the filter).
    page: RefCell<Option<String>>,
    /// The `state` of the sign-in Sovereign AI started in this tab.
    signin: RefCell<Option<String>>,
    /// The page area's size (a new window starts at it).
    size: Cell<(u32, u32)>,
    /// The last click or key in the tab that has not opened a window yet.
    activated: Cell<Option<Instant>>,
    /// A window the page opened.
    opened: RefCell<Option<Opened>>,
}

impl Delegate {
    /// Whether `url` is the sign-in redirect this tab waits for.
    fn is_signin(&self, url: &str) -> bool {
        let expected = self.signin.borrow();
        matches!((loopback_redirect(url), expected.as_ref()), (Some(Redirect { state: Some(s) }), Some(e)) if s == *e)
    }
}

fn string(v: Option<&JSValue>) -> String {
    match v {
        Some(JSValue::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// The extraction script's answer as a [`Page`].
fn page(v: JSValue) -> Result<Page, String> {
    let JSValue::Object(o) = v else { return Err("the page gave no text".into()) };
    let o: &HashMap<String, JSValue> = &o;
    let links = match o.get("links") {
        Some(JSValue::Array(a)) => a
            .iter()
            .filter_map(|l| match l {
                JSValue::Array(pair) => Some((string(pair.first()), string(pair.get(1)))),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    Ok(Page { title: string(o.get("title")), url: string(o.get("url")), text: string(o.get("text")), links })
}

impl WebViewDelegate for Delegate {
    fn notify_url_changed(&self, _webview: WebView, url: Url) {
        *self.page.borrow_mut() = Some(url.to_string());
        self.notices.borrow_mut().push(Notice::Url(url.to_string()));
    }

    fn request_navigation(&self, _webview: WebView, request: NavigationRequest) {
        if self.is_signin(request.url.as_str()) {
            self.notices.borrow_mut().push(Notice::Captured(request.url.to_string()));
            request.deny();
        } else {
            request.allow();
        }
    }

    fn load_web_resource(&self, _webview: WebView, load: WebResourceLoad) {
        let url = load.request.url.as_str().to_string();
        let main = load.request.is_for_main_frame;
        if self.is_signin(&url) {
            // Never loaded: the code is the assistant's. A frame's own
            // redirect is just cancelled.
            if main {
                self.notices.borrow_mut().push(Notice::Captured(url));
            }
            let response = WebResourceResponse::new(load.request.url.as_url().clone());
            load.intercept(response).cancel();
            return;
        }
        let page = if main { None } else { self.page.borrow().clone() };
        let get = load.request.method.as_str() == "GET";
        let referrer = load.request.referrer_url.as_ref().map(|u| u.as_str().to_string());
        let refused = filter::loopback(&url, main, get, referrer.as_deref(), self.page.borrow().as_deref())
            .or_else(|| filter::verdict(&url, page.as_deref()));
        if let Some((host, reason)) = refused {
            self.notices.borrow_mut().push(Notice::Blocked { host, reason });
            let response = WebResourceResponse::new(load.request.url.as_url().clone());
            load.intercept(response).cancel();
        }
        // Anything else: dropping `load` lets it through.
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

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        let asked = self.activated.get().is_some_and(|t| t.elapsed() < POPUP_GRACE);
        if !asked || self.opened.borrow().is_some() {
            // Dropping the request refuses it: `window.open` gives null.
            self.notices.borrow_mut().push(Notice::PopupBlocked);
            return;
        }
        // One window per click or key.
        self.activated.set(None);
        let size = self.size.get();
        let ctx = Rc::new(SwglRenderingContext::new(PhysicalSize::new(size.0, size.1)));
        let delegate = Rc::new(Delegate { size: Cell::new(size), ..Delegate::default() });
        // An auxiliary WebView: the opener's script keeps its handle and
        // the new page its `window.opener`. Hidden until the shell shows it.
        let webview = request.builder(ctx.clone()).delegate(delegate.clone()).build();
        webview.hide();
        *self.opened.borrow_mut() = Some((ctx, delegate, webview, size));
        self.notices.borrow_mut().push(Notice::NewWindow);
    }

    fn notify_closed(&self, _webview: WebView) {
        self.notices.borrow_mut().push(Notice::Closed);
    }
}

/// One Servo for every tab.
pub struct ServoHost {
    servo: Rc<Servo>,
}

impl ServoHost {
    /// A host around a built `servo`.
    pub fn new(servo: Servo) -> Self {
        Self { servo: Rc::new(servo) }
    }
}

impl EngineHost for ServoHost {
    fn name(&self) -> &'static str {
        "servo"
    }

    fn create(&mut self) -> Box<dyn WebEngine> {
        Box::new(ServoEngine::new(self.servo.clone()))
    }

    fn spin(&mut self) {
        self.servo.spin_event_loop();
    }
}

/// A tab: one `WebView`, with its own SWGL rendering context.
pub struct ServoEngine {
    servo: Rc<Servo>,
    ctx: Rc<SwglRenderingContext>,
    delegate: Rc<Delegate>,
    webview: Option<WebView>,
    size: (u32, u32),
    pointer: DevicePoint,
    loading: bool,
    /// A load asked for before the first resize.
    pending: Option<Url>,
    visible: bool,
    /// `SOVEREIGN_BROWSER_DEBUG` is set: print what Servo reports.
    debug: bool,
}

impl ServoEngine {
    /// A tab of `servo`, with no page yet.
    pub fn new(servo: Rc<Servo>) -> Self {
        Self {
            servo,
            ctx: Rc::new(SwglRenderingContext::new(PhysicalSize::new(1, 1))),
            delegate: Rc::new(Delegate::default()),
            webview: None,
            size: (1, 1),
            pointer: DevicePoint::new(0.0, 0.0),
            loading: false,
            pending: None,
            visible: false,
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

    fn expect_signin(&mut self, state: Option<&str>) {
        *self.delegate.signin.borrow_mut() = state.map(str::to_string);
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.size = (width.max(1), height.max(1));
        self.delegate.size.set(self.size);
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
                self.delegate.notices.borrow_mut().push(Notice::Failed(format!("{}: {e}", bridge::session::logged(url))));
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
                if self.visible {
                    w.show();
                } else {
                    w.hide();
                }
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

    fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if let Some(w) = &self.webview {
            if visible {
                w.show();
            } else {
                w.hide();
            }
        }
    }

    fn extract(&mut self) {
        let Some(w) = &self.webview else {
            self.delegate.notices.borrow_mut().push(Notice::Extract(Err("no page".into())));
            return;
        };
        let delegate = self.delegate.clone();
        w.evaluate_javascript(EXTRACT, move |r| {
            let page = r.map_err(|e| format!("the page could not be read: {e:?}")).and_then(page);
            let page = page.map(|mut p| {
                p.text.truncate(floor(&p.text, bridge::MAX_PAGE_TEXT));
                p
            });
            delegate.notices.borrow_mut().push(Notice::Extract(page));
        });
    }

    fn input(&mut self, input: Input) {
        if matches!(input, Input::Key { pressed: true, repeat: false, .. } | Input::Button { pressed: true, .. }) {
            self.delegate.activated.set(Some(Instant::now()));
        }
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

    fn take_new_window(&mut self) -> Option<Box<dyn WebEngine>> {
        let (ctx, delegate, webview, size) = self.delegate.opened.borrow_mut().take()?;
        Some(Box::new(ServoEngine {
            servo: self.servo.clone(),
            ctx,
            delegate,
            webview: Some(webview),
            size,
            pointer: DevicePoint::new(0.0, 0.0),
            loading: true,
            pending: None,
            visible: false,
            debug: self.debug,
        }))
    }
}

/// The largest character boundary of `s` at or below `max`.
fn floor(s: &str, max: usize) -> usize {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    end
}
