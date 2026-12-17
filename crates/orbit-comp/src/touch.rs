// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Touch screens and touchpad gestures.
//!
//! Touches on a client go to the client. Everything else (frames, the
//! desktop between windows) is made for the pointer, so a single finger
//! there acts as the pointer with the left button.

use smithay::backend::input::{
    AbsolutePositionEvent, ButtonState, Event, GestureBeginEvent, GestureEndEvent,
    GesturePinchUpdateEvent as _, GestureSwipeUpdateEvent as _, InputBackend, InputEvent,
    InputTime, TouchEvent, TouchSlot,
};
use smithay::input::pointer::{
    GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent, GesturePinchEndEvent,
    GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent,
};
use smithay::input::touch::{DownEvent, MotionEvent, UpEvent};
use smithay::utils::{Logical, Point, SERIAL_COUNTER};

use crate::input::{Under, BTN_LEFT};
use crate::state::Comp;

impl Comp {
    pub(crate) fn on_gesture<B: InputBackend>(&mut self, event: InputEvent<B>) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let ours = match &event {
            InputEvent::GestureSwipeBegin { event } => self.swipe_begins(event.fingers()),
            InputEvent::GestureSwipeUpdate { event } => {
                let delta = event.delta();
                self.swipe_moves(delta.x, delta.y)
            }
            InputEvent::GestureSwipeEnd { .. } => self.swipe_ends(),
            _ => false,
        };
        if ours {
            return;
        }
        match event {
            InputEvent::GestureSwipeBegin { event } => pointer.gesture_swipe_begin(
                self,
                &GestureSwipeBeginEvent {
                    serial,
                    time: Event::<B>::time(&event),
                    fingers: event.fingers(),
                },
            ),
            InputEvent::GestureSwipeUpdate { event } => pointer.gesture_swipe_update(
                self,
                &GestureSwipeUpdateEvent {
                    time: Event::<B>::time(&event),
                    delta: event.delta(),
                },
            ),
            InputEvent::GestureSwipeEnd { event } => pointer.gesture_swipe_end(
                self,
                &GestureSwipeEndEvent {
                    serial,
                    time: Event::<B>::time(&event),
                    cancelled: event.cancelled(),
                },
            ),
            InputEvent::GesturePinchBegin { event } => pointer.gesture_pinch_begin(
                self,
                &GesturePinchBeginEvent {
                    serial,
                    time: Event::<B>::time(&event),
                    fingers: event.fingers(),
                },
            ),
            InputEvent::GesturePinchUpdate { event } => pointer.gesture_pinch_update(
                self,
                &GesturePinchUpdateEvent {
                    time: Event::<B>::time(&event),
                    delta: event.delta(),
                    scale: event.scale(),
                    rotation: event.rotation(),
                },
            ),
            InputEvent::GesturePinchEnd { event } => pointer.gesture_pinch_end(
                self,
                &GesturePinchEndEvent {
                    serial,
                    time: Event::<B>::time(&event),
                    cancelled: event.cancelled(),
                },
            ),
            InputEvent::GestureHoldBegin { event } => pointer.gesture_hold_begin(
                self,
                &GestureHoldBeginEvent {
                    serial,
                    time: Event::<B>::time(&event),
                    fingers: event.fingers(),
                },
            ),
            InputEvent::GestureHoldEnd { event } => pointer.gesture_hold_end(
                self,
                &GestureHoldEndEvent {
                    serial,
                    time: Event::<B>::time(&event),
                    cancelled: event.cancelled(),
                },
            ),
            _ => {}
        }
    }

    /// Where a touch is on the desktop. Touch screens are built in, so they
    /// belong to the built-in screen if there is one.
    fn touch_position<B: InputBackend>(
        &self,
        event: &impl AbsolutePositionEvent<B>,
    ) -> Option<Point<f64, Logical>> {
        let built_in = |name: &str| {
            ["eDP", "LVDS", "DSI"]
                .iter()
                .any(|kind| name.starts_with(kind))
        };
        let output = self
            .space
            .outputs()
            .find(|o| built_in(&o.name()))
            .or_else(|| self.space.outputs().next())?;
        let geo = self.space.output_geometry(output)?;
        // The glass turns with the screen, its coordinates do not.
        let turn = output.current_transform();
        let flat = turn.invert().transform_size(geo.size);
        let at = event.position_transformed(flat);
        let at = turn.transform_point_in(at, &flat.to_f64());
        Some(at + geo.loc.to_f64())
    }

    pub(crate) fn on_touch<B: InputBackend>(&mut self, event: InputEvent<B>) {
        match event {
            InputEvent::TouchDown { event } => {
                if let Some(pos) = self.touch_position::<B>(&event) {
                    self.touch_down(event.slot(), pos, Event::<B>::time(&event));
                }
            }
            InputEvent::TouchMotion { event } => {
                if let Some(pos) = self.touch_position::<B>(&event) {
                    self.touch_motion(event.slot(), pos, Event::<B>::time(&event));
                }
            }
            InputEvent::TouchUp { event } => {
                self.touch_up(event.slot(), Event::<B>::time(&event));
            }
            InputEvent::TouchCancel { .. } => {
                self.release_touch_pointer(InputTime::now());
                if let Some(touch) = self.seat.get_touch() {
                    touch.cancel(self);
                }
            }
            InputEvent::TouchFrame { .. } => {
                if let Some(touch) = self.seat.get_touch() {
                    touch.frame(self);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn touch_down(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: InputTime,
    ) {
        let Some(touch) = self.seat.get_touch() else {
            return;
        };
        let under = self.under(pos);
        let as_pointer =
            self.screenshots.selection.is_some() || !matches!(under, Under::Surface(..));
        if as_pointer {
            if self.touch_pointer.is_none() {
                self.touch_pointer = Some(slot);
                self.pointer_moved(pos, time);
                self.on_button(BTN_LEFT, ButtonState::Pressed, time);
            }
            return;
        }
        self.logo_tap = false;
        self.press_focus(&under);
        let focus = match under {
            Under::Surface(surface, origin) => Some((surface, origin)),
            _ => None,
        };
        touch.down(
            self,
            focus,
            &DownEvent {
                slot,
                location: pos,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
    }

    pub(crate) fn touch_motion(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: InputTime,
    ) {
        if self.touch_pointer == Some(slot) {
            self.pointer_moved(pos, time);
            return;
        }
        let Some(touch) = self.seat.get_touch() else {
            return;
        };
        let focus = match self.under(pos) {
            Under::Surface(surface, origin) => Some((surface, origin)),
            _ => None,
        };
        touch.motion(
            self,
            focus,
            &MotionEvent {
                slot,
                location: pos,
                time,
            },
        );
    }

    pub(crate) fn touch_up(&mut self, slot: TouchSlot, time: InputTime) {
        if self.touch_pointer == Some(slot) {
            self.release_touch_pointer(time);
            return;
        }
        if let Some(touch) = self.seat.get_touch() {
            touch.up(
                self,
                &UpEvent {
                    slot,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
        }
    }

    fn release_touch_pointer(&mut self, time: InputTime) {
        if self.touch_pointer.take().is_some() {
            self.on_button(BTN_LEFT, ButtonState::Released, time);
        }
    }
}
