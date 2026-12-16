// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The pointer while a menu or another popup holds the input. A drag may
//! only start with the serial of the press it belongs to, and Smithay looks
//! for that at the grab. The grab of the popup knows only its own, so things
//! could not be dragged out of popups; here it takes that of the press for
//! as long as a button is down.

use smithay::backend::input::ButtonState;
use smithay::desktop::{PopupGrab, PopupPointerGrab};
use smithay::input::pointer::{
    AxisFrame, ButtonEvent, Focus, GestureHoldBeginEvent, GestureHoldEndEvent,
    GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
    GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData, MotionEvent, PointerGrab,
    PointerInnerHandle, RelativeMotionEvent,
};
use smithay::input::SeatHandler;
use smithay::utils::{Logical, Point, Serial};

use crate::state::Comp;

type Under = Option<(<Comp as SeatHandler>::PointerFocus, Point<f64, Logical>)>;

pub struct MenuGrab {
    /// Gone once its successor took over.
    popup: Option<PopupPointerGrab<Comp>>,
    chain: PopupGrab<Comp>,
    /// Serial the popup was opened with.
    serial: Serial,
    pressed: bool,
}

impl MenuGrab {
    pub fn new(chain: PopupGrab<Comp>, serial: Serial) -> Self {
        Self {
            popup: Some(PopupPointerGrab::new(&chain)),
            chain,
            serial,
            pressed: false,
        }
    }

    /// The topmost popup, which has the keyboard.
    pub fn menu(&self) -> Option<<Comp as SeatHandler>::KeyboardFocus> {
        (!self.chain.has_ended())
            .then(|| self.chain.current_grab())
            .flatten()
    }

    /// The same grab under another serial.
    fn renew(
        &mut self,
        data: &mut Comp,
        handle: &mut PointerInnerHandle<'_, Comp>,
        serial: Serial,
    ) {
        // Without its popup this one leaves the keyboard alone when it ends.
        let next = Self {
            popup: self.popup.take(),
            chain: self.chain.clone(),
            serial: self.serial,
            pressed: !self.pressed,
        };
        handle.set_grab(self, data, serial, Focus::Keep, next);
    }
}

/// Hands an event on to the popup.
macro_rules! forward {
    ($($name:ident($event:ty);)*) => {$(
        fn $name(
            &mut self,
            data: &mut Comp,
            handle: &mut PointerInnerHandle<'_, Comp>,
            event: $event,
        ) {
            if let Some(p) = &mut self.popup {
                p.$name(data, handle, event);
            }
        }
    )*};
}

impl PointerGrab<Comp> for MenuGrab {
    fn motion(
        &mut self,
        data: &mut Comp,
        handle: &mut PointerInnerHandle<'_, Comp>,
        focus: Under,
        event: &MotionEvent,
    ) {
        if let Some(p) = &mut self.popup {
            p.motion(data, handle, focus, event);
        }
    }

    fn relative_motion(
        &mut self,
        data: &mut Comp,
        handle: &mut PointerInnerHandle<'_, Comp>,
        focus: Under,
        event: &RelativeMotionEvent,
    ) {
        if let Some(p) = &mut self.popup {
            p.relative_motion(data, handle, focus, event);
        }
    }

    fn button(
        &mut self,
        data: &mut Comp,
        handle: &mut PointerInnerHandle<'_, Comp>,
        event: &ButtonEvent,
    ) {
        let Some(popup) = &mut self.popup else {
            return;
        };
        popup.button(data, handle, event);
        // A press outside ended the popups, and this grab with them.
        if self.chain.has_ended() {
            return;
        }
        let down = event.state == ButtonState::Pressed;
        if down && !self.pressed {
            self.renew(data, handle, event.serial);
        } else if !down && self.pressed && handle.current_pressed().is_empty() {
            self.renew(data, handle, self.serial);
        }
    }

    forward! {
        axis(AxisFrame);
        gesture_swipe_begin(&GestureSwipeBeginEvent);
        gesture_swipe_update(&GestureSwipeUpdateEvent);
        gesture_swipe_end(&GestureSwipeEndEvent);
        gesture_pinch_begin(&GesturePinchBeginEvent);
        gesture_pinch_update(&GesturePinchUpdateEvent);
        gesture_pinch_end(&GesturePinchEndEvent);
        gesture_hold_begin(&GestureHoldBeginEvent);
        gesture_hold_end(&GestureHoldEndEvent);
    }

    fn frame(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>) {
        if let Some(p) = &mut self.popup {
            p.frame(data, handle);
        }
    }

    fn start_data(&self) -> &GrabStartData<Comp> {
        self.chain.pointer_grab_start_data()
    }

    fn unset(&mut self, data: &mut Comp) {
        if let Some(p) = &mut self.popup {
            p.unset(data);
        }
    }
}
