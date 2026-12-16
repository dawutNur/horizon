//! Fingers on the window drive play through the on-screen touch controls.

use super::parity_tests::playing;
use horizon_client::motion::PlayerMotion;
use horizon_core::geometry::Vec3;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, Touch, TouchPhase};
use winit::window::WindowId;

/// No window loop runs in these tests.
struct NoEventLoop;

impl crate::game::event_loop::EventLoopCtl for NoEventLoop {
    fn exit(&self) {
        unreachable!("a touch in play does not exit the event loop");
    }

    fn set_control_flow(&self, _: winit::event_loop::ControlFlow) {
        unreachable!("a touch in play does not change the event loop");
    }
}

/// Finger `id` at `x`, `y` (fractions of the 1280 x 720 surface a game without a window has).
fn finger(game: &mut super::super::Game, id: u64, phase: TouchPhase, [x, y]: [f64; 2]) {
    let touch = Touch {
        device_id: DeviceId::dummy(),
        phase,
        location: PhysicalPosition::new(x * 1280.0, y * 720.0),
        force: None,
        id,
    };
    game.touch_input(&NoEventLoop, WindowId::dummy(), touch);
}

#[test]
#[ignore = "daily"]
fn a_thumb_on_the_joystick_walks_and_a_drag_elsewhere_turns_the_view() {
    playing(|game| {
        game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO).unwrap());
        // The default layout's joystick: centred at (0.13, 0.76), 0.32 of the height across.
        finger(game, 1, TouchPhase::Started, [0.13, 0.76]);
        finger(game, 1, TouchPhase::Moved, [0.13, 0.60]);
        game.poll_pads(&NoEventLoop);
        let [strafe, forward] = game.pad.state.left;
        assert!(forward > 0.9 && strafe.abs() < 0.1, "pushed to the rim: {strafe} {forward}");

        // A second finger on open world, dragged right, turns the view right.
        let yaw = game.yaw;
        finger(game, 2, TouchPhase::Started, [0.5, 0.3]);
        finger(game, 2, TouchPhase::Moved, [0.6, 0.3]);
        assert!(game.yaw > yaw, "the view turned: {yaw} -> {}", game.yaw);

        finger(game, 1, TouchPhase::Ended, [0.13, 0.60]);
        finger(game, 2, TouchPhase::Ended, [0.6, 0.3]);
        game.poll_pads(&NoEventLoop);
        assert_eq!(game.pad.state.left, [0.0; 2], "the thumb lifted");
    });
}
