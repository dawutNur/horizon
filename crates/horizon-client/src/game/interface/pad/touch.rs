//! Touch screens: winit's touches drive the on-screen controls
//! (`horizon_client_render::touch`). Nothing here runs until a finger lands on
//! the window; from then on the controls draw over the HUD in play.
//!
//! In play, the controls turn fingers into a [`PadState`] that joins the
//! controller's at the next poll, so moving, jumping, attacking and the rest
//! go through the same mappings a pad's do; a look drag turns the view
//! directly. Over a screen (a menu, the inventory, a prompt), the first finger
//! is the mouse pointer: it moves the cursor and clicks the left button.
use super::super::event_loop::EventLoopCtl;
use super::{Game, Screen};
use horizon_client::actions::Action;
use horizon_client::gamepad::PadState;
use horizon_client::hud::HudBatch;
use horizon_client_render::touch::{self as controls, TouchControls};
use std::collections::BTreeSet;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, ElementState, MouseButton, Touch as Finger, TouchPhase, WindowEvent};
use winit::window::WindowId;

/// `MouseHandler`'s look scale: `look_turn` turns 0.15° per unit.
const DEGREES_PER_LOOK_UNIT: f64 = 0.15;

/// The touch controls and the fingers on the window.
#[derive(Default)]
pub(in crate::game) struct Touch {
    /// The on-screen controls, with the merged touch layout.
    controls: TouchControls,
    /// A finger has touched the window: the controls show in play.
    active: bool,
    /// Every finger down on the window now.
    down: BTreeSet<u64>,
    /// Fingers that were down when play gave way to a screen, or a screen to
    /// play: they act on nothing until they lift.
    stale: BTreeSet<u64>,
    /// The finger acting as the mouse pointer over a screen.
    pointer: Option<u64>,
    /// A screen was over play at the last look.
    in_menu: bool,
}

impl Game<'_> {
    /// One finger landing, moving or lifting on the window.
    pub(in crate::game) fn touch_input(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        window: WindowId,
        finger: Finger,
    ) {
        let [width, height] = self.touch_surface();
        if !self.pad.touch.active {
            self.pad.touch.active = true;
            self.pad.touch.in_menu = self.touch_in_menu();
            self.pad.touch.controls.settings = self.merged_touch_settings();
        }
        self.pad.touch.controls.viewport(width, height);
        let id = finger.id;
        let started = finger.phase == TouchPhase::Started;
        let ended = matches!(finger.phase, TouchPhase::Ended | TouchPhase::Cancelled);
        let position = finger.location;
        let point = [
            (position.x / f64::from(width)) as f32,
            (position.y / f64::from(height)) as f32,
        ];
        if started {
            self.pad.touch.down.insert(id);
        } else if ended {
            self.pad.touch.down.remove(&id);
        }
        if self.pad.touch.stale.contains(&id) {
            if ended {
                self.pad.touch.stale.remove(&id);
            }
            return;
        }
        if self.pad.touch.pointer == Some(id) {
            if ended {
                self.pad.touch.pointer = None;
            }
            self.touch_pointer(event_loop, window, position, started, ended);
            return;
        }
        if self.touch_in_menu() {
            if started && self.pad.touch.pointer.is_none() {
                self.pad.touch.pointer = Some(id);
                self.touch_pointer(event_loop, window, position, true, false);
            }
            return;
        }
        // A tap on the hotbar picks that slot, as its number key does.
        if started && !self.pad.touch.controls.control_at_point(point) {
            let (gui_width, gui_height) = self.gui_size();
            let gui_point = [point[0] * gui_width, point[1] * gui_height];
            if let Some(slot) = controls::hotbar_slot(gui_width, gui_height, gui_point) {
                self.pad.touch.controls.ignore(id);
                self.touch_action(&format!("key.hotbar.{}", slot + 1), true);
                self.touch_action(&format!("key.hotbar.{}", slot + 1), false);
                return;
            }
        }
        let delta = self.pad.touch.controls.update(id, point, started, ended);
        if delta != [0.0; 2] && self.player.is_some() {
            let [yaw, pitch] =
                controls::camera_delta(delta, width, height, &self.pad.touch.controls.settings);
            self.look_turn(
                f64::from(yaw) / DEGREES_PER_LOOK_UNIT,
                f64::from(pitch) / DEGREES_PER_LOOK_UNIT,
            );
        }
        self.touch_requests();
    }

    /// Once per poll, before the pads are read: this tick's state of the
    /// controls, for the pad's own to merge with. At rest when no finger has
    /// touched the window, or a screen is over play.
    pub(in crate::game) fn touch_poll(&mut self) -> PadState {
        if !self.pad.touch.active {
            return PadState::default();
        }
        let in_menu = self.touch_in_menu();
        if in_menu != self.pad.touch.in_menu {
            self.pad.touch.in_menu = in_menu;
            let touch = &mut self.pad.touch;
            touch.controls.clear();
            touch.stale = touch
                .down
                .iter()
                .copied()
                .filter(|id| Some(*id) != touch.pointer)
                .collect();
            if !in_menu {
                // Back in play: pick up a layout or binding changed on the way.
                self.pad.touch.controls.settings = self.merged_touch_settings();
            }
        }
        if in_menu {
            // Releases `clear` left behind still go out.
            self.touch_requests();
            return PadState::default();
        }
        let sneaking = self.keys.held(Action::Sneak);
        let touch = &mut self.pad.touch.controls;
        touch.sneaking = sneaking;
        let mut state = touch.poll_state();
        // A short tap acts once: attack, or use with `held_use`.
        if let Some(use_item) = touch.take_tap() {
            state.triggers[usize::from(!use_item)] = 1.0;
        }
        self.touch_requests();
        state
    }

    /// Draws the on-screen controls over the HUD while playing.
    pub(in crate::game) fn draw_touch_controls(&self, batch: &mut HudBatch) {
        if self.pad.touch.active && !self.touch_in_menu() {
            self.pad.touch.controls.draw(batch, &self.gui.atlas);
        }
    }

    /// A screen, a prompt or no player: fingers work the pointer, not the controls.
    fn touch_in_menu(&self) -> bool {
        self.player.is_none() || self.pad_in_menu() || self.screen != Screen::Playing
    }

    /// The surface the touches are measured on, in physical pixels.
    fn touch_surface(&self) -> [u32; 2] {
        let [width, height] = match (&self.renderer, &self.window) {
            (Some(renderer), _) => [renderer.config.width, renderer.config.height],
            (None, Some(window)) => {
                let size = window.inner_size();
                [size.width, size.height]
            }
            (None, None) => [1280, 720],
        };
        [width.max(1), height.max(1)]
    }

    /// The pointer finger: the cursor follows it, and it holds the left button.
    fn touch_pointer(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        window: WindowId,
        position: PhysicalPosition<f64>,
        press: bool,
        release: bool,
    ) {
        let origin = super::super::input_trace::InputOrigin::User;
        let device_id = DeviceId::dummy();
        self.handle_window_event(
            event_loop,
            window,
            WindowEvent::CursorMoved {
                device_id,
                position,
            },
            origin,
        );
        if press || release {
            let state = if press {
                ElementState::Pressed
            } else {
                ElementState::Released
            };
            self.handle_window_event(
                event_loop,
                window,
                WindowEvent::MouseInput {
                    device_id,
                    state,
                    button: MouseButton::Left,
                },
                origin,
            );
        }
    }

    /// What the controls asked for since the last call: the shortcut
    /// buttons, the custom buttons' keys and the click of a press.
    fn touch_requests(&mut self) {
        let touch = &mut self.pad.touch.controls;
        let chat = std::mem::take(&mut touch.chat_requested);
        let settings = std::mem::take(&mut touch.settings_requested);
        let debug = std::mem::take(&mut touch.debug_requested);
        let perspective = std::mem::take(&mut touch.perspective_requested);
        let clicked = std::mem::take(&mut touch.clicked);
        let keys = touch.key_events();
        if clicked {
            self.audio
                .play("minecraft:ui.button.click", None, 0.25, 1.0);
        }
        for (token, down) in keys {
            self.touch_key(&token, down);
        }
        for (asked, action) in [
            (chat, "key.chat"),
            (debug, "key.debug.overlay"),
            (perspective, "key.togglePerspective"),
        ] {
            if asked {
                self.touch_action(action, true);
                self.touch_action(action, false);
            }
        }
        if settings && !self.touch_in_menu() {
            self.open_options(false);
        }
    }

    /// A custom button's key: `action:<mapping>` acts as that mapping, and
    /// `key.keyboard.<key>` as that key.
    fn touch_key(&mut self, token: &str, down: bool) {
        if let Some(action) = token.strip_prefix("action:") {
            self.touch_action(action, down);
            return;
        }
        let Some(key) = horizon_client::keybinds::key_code(token) else {
            log::warn!("Horizon: touch button key {token} is not a key");
            return;
        };
        if let Err(e) = self.mapped_key(
            key,
            down,
            false,
            key,
            horizon_client::held::Source::Pad,
        ) {
            log::warn!("Horizon: touch button {token}: {e}");
        }
    }

    /// A key mapping pressed or released, as a controller button bound to it is.
    fn touch_action(&mut self, action: &str, down: bool) {
        if let Err(e) = self.pad_action(action, down) {
            log::warn!("Horizon: touch {action}: {e}");
        }
    }
}
