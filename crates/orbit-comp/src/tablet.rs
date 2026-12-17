// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Graphics tablets. A pen moves the pointer as well. Programs that know
//! tablets get the pen with pressure and tilt; for all others, and for
//! frames and the desktop, its tip is the left mouse button.

use smithay::backend::input::{
    ButtonState, Event, InputBackend, InputEvent, ProximityState, TabletToolButtonEvent,
    TabletToolEvent, TabletToolProximityEvent, TabletToolTipEvent, TabletToolTipState,
};
use smithay::input::tablet::tool::{
    AxisFrame, ButtonEvent, DownEvent, MotionEvent, ProximityInEvent, ProximityOutEvent,
    TabletToolHandle, UpEvent,
};
use smithay::input::tablet::{TabletDescriptor, TabletSeatTrait};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::{Logical, Point, SERIAL_COUNTER};

use crate::input::{Under, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use crate::state::Comp;

/// The buttons on a pen, as evdev numbers them.
const BTN_STYLUS: u32 = 0x14b;
const BTN_STYLUS2: u32 = 0x14c;

fn axes<B: InputBackend>(event: &impl TabletToolEvent<B>) -> AxisFrame {
    AxisFrame {
        pressure: event.pressure_has_changed().then(|| event.pressure()),
        distance: event.distance_has_changed().then(|| event.distance()),
        tilt: event.tilt_has_changed().then(|| event.tilt()),
        rotation: event.rotation_has_changed().then(|| event.rotation()),
        slider: event.slider_has_changed().then(|| event.slider_position()),
        wheel: event
            .wheel_has_changed()
            .then(|| (event.wheel_delta(), event.wheel_delta_discrete())),
    }
}

impl Comp {
    /// Tablets cover the screen that is in use.
    fn pen_position<B: InputBackend>(
        &self,
        event: &impl TabletToolEvent<B>,
    ) -> Option<Point<f64, Logical>> {
        let geo = self.space.output_geometry(&self.current_output()?)?;
        Some(event.position_transformed(geo.size) + geo.loc.to_f64())
    }

    /// The client under the pen, if it knows tablets.
    fn pen_target(
        &self,
        tool: &TabletToolHandle<Comp>,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let Under::Surface(surface, origin) = self.under(pos) else {
            return None;
        };
        let client = surface.client()?;
        let knows = tool.client_tools(&client).next().is_some();
        (knows && self.screenshots.selection.is_none()).then_some((surface, origin))
    }

    pub(crate) fn on_tablet<B: InputBackend>(&mut self, event: InputEvent<B>) {
        match event {
            InputEvent::TabletToolProximity { event } => self.pen_proximity::<B>(&event),
            InputEvent::TabletToolAxis { event } => {
                let (Some(pos), Some(tool)) = (
                    self.pen_position::<B>(&event),
                    self.seat.tablet_seat().get_tool(&event.tool()),
                ) else {
                    return;
                };
                let time = Event::<B>::time(&event);
                self.pointer_moved(pos, time);
                let target = self.pen_target(&tool, pos);
                tool.axis(self, axes::<B>(&event));
                tool.motion(
                    self,
                    target,
                    &MotionEvent {
                        location: pos,
                        serial: SERIAL_COUNTER.next_serial(),
                        time,
                    },
                );
                tool.frame(self, time);
            }
            InputEvent::TabletToolTip { event } => {
                let Some(tool) = self.seat.tablet_seat().get_tool(&event.tool()) else {
                    return;
                };
                let time = Event::<B>::time(&event);
                let serial = SERIAL_COUNTER.next_serial();
                let pos = self.pointer_location();
                match event.tip_state() {
                    TabletToolTipState::Down if self.pen_target(&tool, pos).is_some() => {
                        self.press_focus(&self.under(pos));
                        tool.down(self, &DownEvent { serial, time });
                        tool.frame(self, time);
                    }
                    TabletToolTipState::Down => {
                        self.pen_clicks = true;
                        self.on_button(BTN_LEFT, ButtonState::Pressed, time);
                    }
                    TabletToolTipState::Up if std::mem::take(&mut self.pen_clicks) => {
                        self.on_button(BTN_LEFT, ButtonState::Released, time);
                    }
                    TabletToolTipState::Up => {
                        tool.up(self, &UpEvent { serial, time });
                        tool.frame(self, time);
                    }
                }
            }
            InputEvent::TabletToolButton { event } => {
                let Some(tool) = self.seat.tablet_seat().get_tool(&event.tool()) else {
                    return;
                };
                let time = Event::<B>::time(&event);
                let (button, state) = (event.button(), event.button_state());
                if self.pen_target(&tool, self.pointer_location()).is_none() {
                    let like = match button {
                        BTN_STYLUS => BTN_RIGHT,
                        BTN_STYLUS2 => BTN_MIDDLE,
                        other => other,
                    };
                    self.on_button(like, state, time);
                    return;
                }
                tool.button(
                    self,
                    &ButtonEvent {
                        serial: SERIAL_COUNTER.next_serial(),
                        button,
                        state,
                        time,
                    },
                );
                tool.frame(self, time);
            }
            _ => {}
        }
    }

    fn pen_proximity<B: InputBackend>(&mut self, event: &B::TabletToolProximityEvent) {
        let seat = self.seat.tablet_seat();
        let Some(tablet) = seat.get_tablet(&TabletDescriptor::from(&Event::<B>::device(event)))
        else {
            return;
        };
        let dh = self.dh.clone();
        let tool = match seat.get_tool(&event.tool()) {
            Some(t) => t,
            None => seat.add_wp_tool(self, &dh, &event.tool()),
        };
        let time = Event::<B>::time(event);
        let serial = SERIAL_COUNTER.next_serial();
        match event.state() {
            ProximityState::In => {
                let Some(pos) = self.pen_position::<B>(event) else {
                    return;
                };
                self.pointer_moved(pos, time);
                let target = self.pen_target(&tool, pos);
                tool.proximity_in(
                    self,
                    target,
                    tablet,
                    &ProximityInEvent {
                        location: pos,
                        axis: Some(axes::<B>(event)),
                        serial,
                        time,
                    },
                );
            }
            ProximityState::Out => {
                if std::mem::take(&mut self.pen_clicks) {
                    self.on_button(BTN_LEFT, ButtonState::Released, time);
                }
                tool.proximity_out(self, &ProximityOutEvent { serial, time });
            }
        }
        tool.frame(self, time);
    }
}
