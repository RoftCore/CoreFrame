/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Minimal Servo viewer for CoreFrame.
//!
//! Started as a copy of Servo's official `winit_minimal` example
//! (components/servo/examples/winit_minimal.rs), extended with:
//! - `<url> [title]` arguments and a 1280x800 "CoreFrame" window;
//! - input forwarding (mouse, wheel, keyboard, IME, focus), adapted from
//!   servoshell's `desktop/headed_window.rs` + `desktop/keyutils.rs`;
//! - no tabs, no URL bar, no egui.
//!
//! Usage: `cfview.exe <url> [title]`.

use std::cell::{Cell, RefCell};
use std::error::Error;
use std::rc::Rc;

use euclid::{Scale, Size2D};
use servo::{
    CompositionEvent, CompositionState, ImeEvent, InputEvent, MouseButton, MouseButtonAction,
    MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent, RenderingContext, Servo,
    ServoBuilder, WebView, WebViewBuilder, WheelDelta, WheelEvent, WheelMode,
    Preferences, WindowRenderingContext,
};
use surfman::declare_surfman;
use tracing::warn;
use url::Url;
use webrender_api::units::{DevicePixel, DevicePoint};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{
    ElementState, Ime, MouseButton as WinitMouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::EventLoop;
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::Window;

mod keyutils;

// Select the discrete GPU on hybrid laptops (surfman/ANGLE); also silences the
// "Could not find the NVIDIA and/or AMD GPU selection symbols" warning.
declare_surfman!();

fn main() -> Result<(), Box<dyn Error>> {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("Failed to install crypto provider");

    let mut args = std::env::args().skip(1);
    let url = args
        .next()
        .unwrap_or_else(|| "https://demo.servo.org/experiments/twgl-tunnel/".to_string());
    let title = args.next().unwrap_or_else(|| "CoreFrame".to_string());
    let url = Url::parse(&url)?;
    println!("cfview: url={url} title={title}");

    let event_loop = EventLoop::with_user_event()
        .build()
        .expect("Failed to create EventLoop");
    let mut app = App::new(&event_loop, url, title);
    Ok(event_loop.run_app(&mut app)?)
}

struct AppState {
    window: Window,
    servo: Servo,
    rendering_context: Rc<WindowRenderingContext>,
    webviews: RefCell<Vec<WebView>>,
    modifiers: Cell<ModifiersState>,
    pointer_position: Cell<DevicePoint>,
}

impl ::servo::WebViewDelegate for AppState {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.window.request_redraw();
    }

    // Let the page pick the OS cursor (pointer over links, text I-beam, resize
    // handles, ...). None means "hide the cursor" and is left alone.
    fn notify_cursor_changed(&self, _webview: WebView, cursor: servo::Cursor) {
        use winit::window::CursorIcon;
        let icon = match cursor {
            servo::Cursor::None => return,
            servo::Cursor::Default => CursorIcon::Default,
            servo::Cursor::Pointer => CursorIcon::Pointer,
            servo::Cursor::ContextMenu => CursorIcon::ContextMenu,
            servo::Cursor::Help => CursorIcon::Help,
            servo::Cursor::Progress => CursorIcon::Progress,
            servo::Cursor::Wait => CursorIcon::Wait,
            servo::Cursor::Cell => CursorIcon::Cell,
            servo::Cursor::Crosshair => CursorIcon::Crosshair,
            servo::Cursor::Text => CursorIcon::Text,
            servo::Cursor::VerticalText => CursorIcon::VerticalText,
            servo::Cursor::Alias => CursorIcon::Alias,
            servo::Cursor::Copy => CursorIcon::Copy,
            servo::Cursor::Move => CursorIcon::Move,
            servo::Cursor::NoDrop => CursorIcon::NoDrop,
            servo::Cursor::NotAllowed => CursorIcon::NotAllowed,
            servo::Cursor::Grab => CursorIcon::Grab,
            servo::Cursor::Grabbing => CursorIcon::Grabbing,
            servo::Cursor::EResize => CursorIcon::EResize,
            servo::Cursor::NResize => CursorIcon::NResize,
            servo::Cursor::NeResize => CursorIcon::NeResize,
            servo::Cursor::NwResize => CursorIcon::NwResize,
            servo::Cursor::SResize => CursorIcon::SResize,
            servo::Cursor::SeResize => CursorIcon::SeResize,
            servo::Cursor::SwResize => CursorIcon::SwResize,
            servo::Cursor::WResize => CursorIcon::WResize,
            servo::Cursor::EwResize => CursorIcon::EwResize,
            servo::Cursor::NsResize => CursorIcon::NsResize,
            servo::Cursor::NeswResize => CursorIcon::NeswResize,
            servo::Cursor::NwseResize => CursorIcon::NwseResize,
            servo::Cursor::ColResize => CursorIcon::ColResize,
            servo::Cursor::RowResize => CursorIcon::RowResize,
            servo::Cursor::AllScroll => CursorIcon::AllScroll,
            servo::Cursor::ZoomIn => CursorIcon::ZoomIn,
            servo::Cursor::ZoomOut => CursorIcon::ZoomOut,
            _ => CursorIcon::Default,
        };
        self.window.set_cursor(icon);
    }
}

impl AppState {
    fn webview(&self) -> Option<WebView> {
        self.webviews.borrow().last().cloned()
    }
}

enum App {
    Initial(Waker, Url, String),
    Running(Rc<AppState>),
}

impl App {
    fn new(event_loop: &EventLoop<WakerEvent>, url: Url, title: String) -> Self {
        Self::Initial(Waker::new(event_loop), url, title)
    }
}

impl ApplicationHandler<WakerEvent> for App {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        if let Self::Initial(waker, url, title) = self {
            let display_handle = event_loop
                .display_handle()
                .expect("Failed to get display handle");
            let window = event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(title.clone())
                        .with_inner_size(LogicalSize::new(1280.0, 800.0)),
                )
                .expect("Failed to create winit Window");
            let window_handle = window.window_handle().expect("Failed to get window handle");

            let rendering_context = Rc::new(
                WindowRenderingContext::new(display_handle, window_handle, window.inner_size())
                    .expect("Could not create RenderingContext for window."),
            );
            let _ = rendering_context.make_current();

            // contenteditable typing routes through execCommand in Servo;
            // without this pref perform_editing_action returns false and no
            // beforeinput ever fires (DSH/Lexical cannot type at all).
            let mut preferences = Preferences::default();
            preferences.dom_exec_command_enabled = true;
            let servo = ServoBuilder::default()
                .event_loop_waker(Box::new(waker.clone()))
                .preferences(preferences)
                .build();
            servo.setup_logging();

            window.set_ime_allowed(true);

            let app_state = Rc::new(AppState {
                window,
                servo,
                rendering_context,
                webviews: Default::default(),
                modifiers: Cell::new(ModifiersState::empty()),
                pointer_position: Cell::new(DevicePoint::default()),
            });

            let url = url.clone();
            let webview =
                WebViewBuilder::new(&app_state.servo, app_state.rendering_context.clone())
                    .url(url)
                    .hidpi_scale_factor(Scale::new(app_state.window.scale_factor() as f32))
                    .delegate(app_state.clone())
                    .build();

            app_state.webviews.borrow_mut().push(webview);
            println!("cfview: window created");
            *self = Self::Running(app_state);
        }
    }

    fn user_event(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop, _event: WakerEvent) {
        if let Self::Running(state) = self {
            state.servo.spin_event_loop();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        if let Self::Running(state) = self {
            state.servo.spin_event_loop();
        }
        let Self::Running(state) = self else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            },
            WindowEvent::RedrawRequested => {
                state.webviews.borrow().last().unwrap().paint();
                state.rendering_context.present();
            },
            WindowEvent::Resized(new_size) => {
                if let Some(webview) = state.webview() {
                    webview.resize(new_size);
                }
            },
            WindowEvent::Focused(focused) => {
                if let Some(webview) = state.webview() {
                    webview.set_focused(focused);
                }
            },
            WindowEvent::ModifiersChanged(modifiers) => {
                state.modifiers.set(modifiers.state());
            },
            WindowEvent::CursorMoved { position, .. } => {
                let point = DevicePoint::new(position.x as f32, position.y as f32);
                state.pointer_position.set(point);
                if let Some(webview) = state.webview() {
                    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
                        point.into(),
                    )));
                }
            },
            WindowEvent::CursorLeft { .. } => {
                if let Some(webview) = state.webview() {
                    webview.notify_input_event(InputEvent::MouseLeftViewport(
                        MouseLeftViewportEvent::default(),
                    ));
                }
            },
            WindowEvent::MouseInput { state: button_state, button, .. } => {
                if let Some(webview) = state.webview() {
                    let point = state.pointer_position.get();
                    let mouse_button = match button {
                        WinitMouseButton::Left => MouseButton::Primary,
                        WinitMouseButton::Right => MouseButton::Secondary,
                        WinitMouseButton::Middle => MouseButton::Auxiliary,
                        WinitMouseButton::Back => MouseButton::Back,
                        WinitMouseButton::Forward => MouseButton::Forward,
                        WinitMouseButton::Other(value) => MouseButton::Other(value),
                    };
                    let action = match button_state {
                        ElementState::Pressed => MouseButtonAction::Down,
                        ElementState::Released => MouseButtonAction::Up,
                    };
                    webview.notify_input_event(InputEvent::MouseButton(
                        MouseButtonEvent::new(action, mouse_button, point.into()),
                    ));
                }
            },
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(webview) = state.webview() {
                    let (delta_x, delta_y) = match delta {
                        MouseScrollDelta::LineDelta(dx, dy) => {
                            ((dx * 76.0) as f64, (dy * 76.0) as f64)
                        },
                        MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y),
                    };
                    let delta = WheelDelta {
                        x: delta_x,
                        y: delta_y,
                        z: 0.0,
                        mode: WheelMode::DeltaPixel,
                    };
                    let modifiers = keyutils::keyboard_modifiers_from_winit_modifiers(
                        state.modifiers.get(),
                    );
                    webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                        delta,
                        state.pointer_position.get().into(),
                        modifiers,
                    )));
                }
            },
            WindowEvent::KeyboardInput { event, .. } => {
                if let Some(webview) = state.webview() {
                    let keyboard_event =
                        keyutils::keyboard_event_from_winit(&event, state.modifiers.get());
                    webview.notify_input_event(InputEvent::Keyboard(keyboard_event));
                }
            },
            WindowEvent::Ime(ime) => {
                if let Some(webview) = state.webview() {
                    match ime {
                        Ime::Enabled => {
                            webview.notify_input_event(InputEvent::Ime(ImeEvent::Composition(
                                CompositionEvent {
                                    state: CompositionState::Start,
                                    data: String::new(),
                                },
                            )));
                        },
                        Ime::Preedit(text, _) => {
                            webview.notify_input_event(InputEvent::Ime(ImeEvent::Composition(
                                CompositionEvent {
                                    state: CompositionState::Update,
                                    data: text,
                                },
                            )));
                        },
                        Ime::Commit(text) => {
                            webview.notify_input_event(InputEvent::Ime(ImeEvent::Composition(
                                CompositionEvent {
                                    state: CompositionState::Update,
                                    data: text.clone(),
                                },
                            )));
                            webview.notify_input_event(InputEvent::Ime(ImeEvent::Composition(
                                CompositionEvent {
                                    state: CompositionState::End,
                                    data: text,
                                },
                            )));
                        },
                        Ime::Disabled => {
                            webview.notify_input_event(InputEvent::Ime(ImeEvent::Dismissed));
                        },
                    }
                }
            },
            _ => {},
        }
    }
}

#[derive(Clone)]
struct Waker(winit::event_loop::EventLoopProxy<WakerEvent>);
#[derive(Debug)]
struct WakerEvent;

impl Waker {
    fn new(event_loop: &EventLoop<WakerEvent>) -> Self {
        Self(event_loop.create_proxy())
    }
}

impl embedder_traits::EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn embedder_traits::EventLoopWaker> {
        Box::new(Self(self.0.clone()))
    }

    fn wake(&self) {
        if let Err(error) = self.0.send_event(WakerEvent) {
            warn!(?error, "Failed to wake event loop");
        }
    }
}

pub fn winit_size_to_euclid_size<T>(size: PhysicalSize<T>) -> Size2D<T, DevicePixel> {
    Size2D::new(size.width, size.height)
}
