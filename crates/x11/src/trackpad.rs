//! XInput 2.4 supplies gestures on the regular shell connection. No access
//! to raw input devices, polling or helper daemon is necessary.
use crate::{Display, Event, Result, XEvent};
use mimshel_core::trackpad::{Stroke, Trackpad};
use x11rb::connection::Connection;
use x11rb::protocol::{xinput as xi, xproto as xp, xtest};
use xi::ConnectionExt as _;
use xp::ConnectionExt as _;

const MASTER: u16 = 1; // XIAllMasterDevices
const ANY: &[u32] = &[1 << 31]; // XIAnyModifier, including NumLock
// GestureSwipeEnd is event 32, the first bit in the second mask word.
const SWIPE: &[u32] = &[(1 << 30) | (1 << 31), 1];
const PINCH: u32 = (1 << 27) | (1 << 28) | (1 << 29);

#[derive(Default)]
pub(super) struct Tracker {
    stroke: Stroke,
    sensitivity: u32,
}

impl Tracker {
    pub fn translate(&mut self, ev: XEvent) -> Event {
        let fp = |x: i32| x as f32 / 65536.;
        let (source, cancelled) = match ev {
            XEvent::XinputGestureSwipeBegin(e) => {
                self.stroke.begin(e.sourceid, e.detail, false);
                return Event::Other;
            }
            XEvent::XinputGestureSwipeUpdate(e) => {
                self.stroke.swipe(e.sourceid, fp(e.delta_x), fp(e.delta_y));
                return Event::Other;
            }
            XEvent::XinputGesturePinchBegin(e) => {
                self.stroke.begin(e.sourceid, e.detail, true);
                return Event::Other;
            }
            XEvent::XinputGesturePinchUpdate(e) => {
                self.stroke.pinch(e.sourceid, fp(e.scale));
                return Event::Other;
            }
            XEvent::XinputGestureSwipeEnd(e) => (e.sourceid, u32::from(e.flags) & 1 != 0),
            XEvent::XinputGesturePinchEnd(e) => (e.sourceid, u32::from(e.flags) & 1 != 0),
            _ => return Event::Other,
        };
        self.stroke
            .finish(source, cancelled, self.sensitivity)
            .map_or(Event::Other, Event::Gesture)
    }
}

impl Display {
    fn xi_gestures(&self) -> Result<bool> {
        let v = self.conn.xinput_xi_query_version(2, 4)?.reply()?;
        Ok((v.major_version, v.minor_version) >= (2, 4))
    }

    pub fn trackpad_capable(&self) -> bool {
        self.xi_gestures().unwrap_or(false)
            && self
                .conn
                .xinput_xi_query_device(0u16)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|devices| {
                    devices.infos.iter().any(|d| {
                        d.enabled
                            && d.classes
                                .iter()
                                .any(|c| matches!(c.data, xi::DeviceClassData::Gesture(_)))
                    })
                })
    }

    /// Passive grabs only for shell-owned gestures. With default zoom a
    /// browser can use its own smooth pinch, and unhandled pinches reach root.
    pub fn watch_trackpad(&self, pad: &Trackpad) -> Result<()> {
        if !self.xi_gestures()? {
            return Ok(());
        }
        *self.tracker.lock().unwrap_or_else(|p| p.into_inner()) = Tracker {
            sensitivity: pad.sensitivity,
            ..Tracker::default()
        };
        let native = pad.pinches() && pad.native_zoom();
        self.conn
            .xinput_xi_select_events(
                self.root,
                &[
                    xi::EventMask {
                        deviceid: MASTER,
                        mask: vec![xi::XIEventMask::from(if native { PINCH } else { 0 })],
                    },
                    xi::EventMask {
                        deviceid: 0,
                        mask: vec![xi::XIEventMask::HIERARCHY],
                    },
                ],
            )?
            .check()?;
        let mut busy = false;
        for (kind, mask, enabled) in [
            (xi::GrabType::GESTURE_SWIPE_BEGIN, SWIPE, pad.swipes()),
            (
                xi::GrabType::GESTURE_PINCH_BEGIN,
                &[PINCH][..],
                pad.pinches() && !native,
            ),
        ] {
            if enabled {
                let result = self
                    .conn
                    .xinput_xi_passive_grab_device(
                        x11rb::CURRENT_TIME,
                        self.root,
                        x11rb::NONE,
                        0,
                        MASTER,
                        kind,
                        xi::GrabMode22::ASYNC,
                        xp::GrabMode::ASYNC,
                        xi::GrabOwner::NO_OWNER,
                        mask,
                        ANY,
                    )?
                    .reply()?;
                busy |= !result.modifiers.is_empty();
            } else {
                self.conn
                    .xinput_xi_passive_ungrab_device(self.root, 0, MASTER, kind, ANY)?
                    .check()?;
            }
        }
        if busy {
            return Err("another client owns the gesture".into());
        }
        Ok(())
    }

    /// Ctrl+wheel fallback for clients without pinch support. Do not combine
    /// with held buttons/modifiers, or release a modifier held by the user.
    pub fn zoom_at_pointer(&self, enlarge: bool) -> Result<()> {
        let pointer = self.conn.query_pointer(self.root)?.reply()?;
        let ctrl = {
            let map = self.keymap.lock().unwrap_or_else(|p| p.into_inner());
            if pointer.child == x11rb::NONE || u16::from(pointer.mask) & !(map.num_lock | 2) != 0 {
                return Ok(());
            }
            (map.min_code..=self.conn.setup().max_keycode)
                .find(|&code| map.row(code).first() == Some(&xkeysym::key::Control_L))
        };
        let Some(ctrl) = ctrl else {
            return Ok(());
        };
        let wheel = if enlarge { 4 } else { 5 };
        for (kind, code) in [
            (xp::KEY_PRESS_EVENT, ctrl),
            (xp::BUTTON_PRESS_EVENT, wheel),
            (xp::BUTTON_RELEASE_EVENT, wheel),
            (xp::KEY_RELEASE_EVENT, ctrl),
        ] {
            xtest::fake_input(
                &self.conn,
                kind,
                code,
                x11rb::CURRENT_TIME,
                x11rb::NONE,
                0,
                0,
                0,
            )?;
        }
        self.conn.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimshel_core::trackpad::Gesture;

    #[test]
    fn four_finger_swipes_keep_their_own_direction_and_honor_cancellation() {
        let mut tracker = Tracker {
            sensitivity: 50,
            ..Tracker::default()
        };
        for (dx, dy, expected) in [
            (-94, 8, Event::Gesture(Gesture::FourLeft)),
            (111, -3, Event::Gesture(Gesture::FourRight)),
            (10, 78, Event::Gesture(Gesture::FourDown)),
            (90, 92, Event::Other),
        ] {
            for cancel in [false, true] {
                let mut swipe = xi::GestureSwipeBeginEvent {
                    sourceid: 11,
                    detail: 4,
                    ..Default::default()
                };
                tracker.translate(XEvent::XinputGestureSwipeBegin(swipe));
                swipe.delta_x = dx * 65536;
                swipe.delta_y = dy * 65536;
                tracker.translate(XEvent::XinputGestureSwipeUpdate(swipe));
                if cancel {
                    swipe.flags = xi::GestureSwipeEventFlags::GESTURE_SWIPE_CANCELLED;
                }
                let end = XEvent::XinputGestureSwipeEnd(swipe);
                assert_eq!(
                    tracker.translate(end),
                    if cancel { Event::Other } else { expected }
                );
                assert_eq!(
                    tracker.translate(XEvent::XinputGestureSwipeEnd(swipe)),
                    Event::Other
                );
            }
        }
    }

    #[test]
    fn signed_fixed_point_and_cancelled_frames() {
        let mut tracker = Tracker {
            sensitivity: 50,
            ..Tracker::default()
        };
        let mut swipe = xi::GestureSwipeBeginEvent {
            sourceid: 11,
            detail: 4,
            ..Default::default()
        };
        tracker.translate(XEvent::XinputGestureSwipeBegin(swipe));
        swipe.delta_y = -32 * 65536;
        tracker.translate(XEvent::XinputGestureSwipeUpdate(swipe));
        tracker.translate(XEvent::XinputGestureSwipeUpdate(swipe));
        assert_eq!(
            tracker.translate(XEvent::XinputGestureSwipeEnd(swipe)),
            Event::Gesture(Gesture::FourUp)
        );
        let mut pinch = xi::GesturePinchBeginEvent {
            sourceid: 11,
            detail: 2,
            ..Default::default()
        };
        for cancel in [false, true] {
            tracker.translate(XEvent::XinputGesturePinchBegin(pinch));
            pinch.scale = 32768;
            tracker.translate(XEvent::XinputGesturePinchUpdate(pinch));
            if cancel {
                pinch.flags = xi::GesturePinchEventFlags::GESTURE_PINCH_CANCELLED;
            }
            assert_eq!(
                tracker.translate(XEvent::XinputGesturePinchEnd(pinch)),
                if cancel {
                    Event::Other
                } else {
                    Event::Gesture(Gesture::Pinch)
                }
            );
        }
    }
}
