//! The test window owns an X selection only for the lifetime of the test tab.
//! The daemon forwards grabbed strokes as display-only summaries. The window
//! itself listens for gestures not grabbed by the daemon (e.g. native pinch).
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Route {
    Command(u32),
    Test(u32, u32),
}

impl Route {
    fn choose(active: u32, owner: u32, over: bool, token: u32) -> Option<Self> {
        if owner == 0 || (owner != active && !over) {
            Some(Self::Command(active))
        } else if owner == active && over && token != 0 {
            Some(Self::Test(owner, token))
        } else {
            // The test window has focus or the pointer, but not both.
            None
        }
    }
}

fn encode(token: u32, s: Sample) -> [u32; 5] {
    let code = s.direction.map_or(0, |g| g as u32 + 1) | ((s.outcome as u32) << 8);
    [token, s.fingers, code, s.amount, s.threshold]
}

fn decode([_, fingers, code, amount, threshold]: [u32; 5]) -> Option<Sample> {
    let direction = match code & 255 {
        0 => None,
        n => Some(*Gesture::ALL.get(n as usize - 1)?),
    };
    let outcome = *[
        Outcome::Detected,
        Outcome::Short,
        Outcome::Diagonal,
        Outcome::Cancelled,
        Outcome::Unsupported,
    ]
    .get((code >> 8) as usize)?;
    if threshold == 0
        || fingers == 0
        || fingers > 32
        || (outcome == Outcome::Detected && direction.is_none())
    {
        return None;
    }
    Some(Sample {
        fingers,
        direction,
        amount,
        threshold,
        outcome,
    })
}

impl Display {
    pub fn set_gesture_test(&self, window: u32, levels: Option<(u32, u32)>) -> Result<()> {
        if !self.xi_gestures()? {
            return Ok(());
        }
        let mut state = self.tracker.lock().unwrap_or_else(|p| p.into_inner());
        state.local = None;
        state.route = None;
        let atom = self.atoms._MIMSHEL_TRACKPAD_TEST;
        let mask = if levels.is_some() {
            [SWIPE[0] | PINCH, SWIPE[1]]
        } else {
            [0, 0]
        };
        self.conn
            .xinput_xi_select_events(
                window,
                &[xi::EventMask {
                    deviceid: MASTER,
                    mask: mask.into_iter().map(xi::XIEventMask::from).collect(),
                }],
            )?
            .check()?;
        if let Some((swipe, pinch)) = levels {
            state.token = state.token.wrapping_add(1).max(1);
            state.sensitivity = swipe;
            state.pinch_sensitivity = pinch;
            self.conn
                .change_property32(
                    xp::PropMode::REPLACE,
                    window,
                    atom,
                    xp::AtomEnum::CARDINAL,
                    &[state.token],
                )?
                .check()?;
            self.conn
                .set_selection_owner(window, atom, x11rb::CURRENT_TIME)?
                .check()?;
            state.local = Some(window);
        } else {
            if self.conn.get_selection_owner(atom)?.reply()?.owner == window {
                self.conn
                    .set_selection_owner(x11rb::NONE, atom, x11rb::CURRENT_TIME)?
                    .check()?;
            }
            self.conn.delete_property(window, atom)?.check()?;
        }
        Ok(())
    }

    fn gesture_route(&self) -> Option<Route> {
        let atom = self.atoms._MIMSHEL_TRACKPAD_TEST;
        let selection = self.conn.get_selection_owner(atom).ok()?;
        let active = self.active_window().unwrap_or_default();
        let owner = selection.reply().ok()?.owner;
        if owner == 0 {
            return Some(Route::Command(active));
        }
        // Follow the pointer through window manager decorations only while
        // a test is open. An obscured test window must not silence another app.
        let mut w = self.root;
        for _ in 0..12 {
            w = self.conn.query_pointer(w).ok()?.reply().ok()?.child;
            if w == owner || w == 0 {
                break;
            }
        }
        let token = if owner == active && w == owner {
            self.conn
                .get_property(false, owner, atom, xp::AtomEnum::CARDINAL, 0, 1)
                .ok()?
                .reply()
                .ok()?
                .value32()?
                .next()?
        } else {
            0
        };
        Route::choose(active, owner, w == owner, token)
    }

    pub fn gesture_current(&self, window: u32) -> bool {
        self.gesture_route() == Some(Route::Command(window))
    }

    pub(crate) fn handle_gesture(&self, ev: XEvent) -> Event {
        let mut state = self.tracker.lock().unwrap_or_else(|p| p.into_inner());
        if matches!(
            ev,
            XEvent::XinputGestureSwipeBegin(_) | XEvent::XinputGesturePinchBegin(_)
        ) {
            state.route = self.gesture_route();
        }
        let Some(sample) = state.feed(ev) else {
            return Event::Other;
        };
        let Some(route) = state
            .route
            .take()
            .filter(|r| Some(*r) == self.gesture_route())
        else {
            return Event::Other;
        };
        match (state.local, route) {
            (None, Route::Command(window)) => sample
                .recognized()
                .map_or(Event::Other, |g| Event::Gesture(g, window)),
            (Some(local), Route::Test(w, token)) if local == w && token == state.token => {
                Event::GestureTest(sample)
            }
            (None, Route::Test(w, token)) => {
                let event = xp::ClientMessageEvent::new(
                    32,
                    w,
                    self.atoms._MIMSHEL_TRACKPAD_SAMPLE,
                    encode(token, sample),
                );
                let _ = self
                    .conn
                    .send_event(false, w, xp::EventMask::NO_EVENT, event);
                let _ = self.conn.flush();
                Event::Other
            }
            _ => Event::Other,
        }
    }

    pub(crate) fn receive_sample(&self, w: u32, data: [u32; 5]) -> Event {
        let state = self.tracker.lock().unwrap_or_else(|p| p.into_inner());
        if state.local == Some(w) && state.token == data[0] {
            decode(data).map_or(Event::Other, Event::GestureTest)
        } else {
            Event::Other
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_focused_test_under_the_pointer_receives_gestures() {
        assert_eq!(Route::choose(4, 4, true, 5), Some(Route::Test(4, 5)));
        assert_eq!(Route::choose(4, 3, true, 5), None);
        assert_eq!(Route::choose(4, 4, false, 5), None);
        assert_eq!(Route::choose(4, 3, false, 0), Some(Route::Command(4)));
        assert_eq!(Route::choose(0, 0, false, 0), Some(Route::Command(0)));
    }

    #[test]
    fn summary_messages_are_bounded_and_display_only() {
        for g in Gesture::ALL {
            for outcome in [
                Outcome::Detected,
                Outcome::Short,
                Outcome::Diagonal,
                Outcome::Cancelled,
                Outcome::Unsupported,
            ] {
                let s = Sample {
                    direction: Some(g),
                    fingers: g.fingers(),
                    amount: 42,
                    threshold: 58,
                    outcome,
                };
                assert_eq!(decode(encode(7, s)), Some(s));
            }
        }
        assert!(decode([0; 5]).is_none());
        assert!(decode([1, 4, 0xffff, 50, 5]).is_none());
        assert!(decode([1, 4, 11, 50, 5]).is_none());
    }

    #[test]
    #[ignore = "requires a dedicated Xvfb display with XI 2.4"]
    fn test_tab_routes_and_cancels_real_x11_messages() -> Result<()> {
        assert_eq!(std::env::var("MIMSHEL_LAB").as_deref(), Ok("private"));
        let shell = Display::connect()?;
        let settings = Display::connect()?;
        let w = settings.create_popup("mimshel-settings")?.id();
        let other = settings.create_popup("other")?.id();
        settings.conn.map_window(w)?.check()?;
        let active = |id| -> Result<()> {
            settings
                .conn
                .change_property32(
                    xp::PropMode::REPLACE,
                    settings.root,
                    settings.atoms._NET_ACTIVE_WINDOW,
                    xp::AtomEnum::WINDOW,
                    &[id],
                )?
                .check()?;
            Ok(())
        };
        let point = |x: i16| -> Result<()> {
            settings
                .conn
                .warp_pointer(x11rb::NONE, settings.root, 0, 0, 0, 0, x, x)?
                .check()?;
            Ok(())
        };
        active(w)?;
        point(0)?;
        shell.watch_trackpad(&Trackpad::default())?;
        let stroke = xi::GestureSwipeBeginEvent {
            sourceid: 11,
            detail: 4,
            delta_y: 80 * 65536,
            ..Default::default()
        };
        let begin = |d: &Display| {
            d.handle_gesture(XEvent::XinputGestureSwipeBegin(stroke));
            d.handle_gesture(XEvent::XinputGestureSwipeUpdate(stroke));
        };
        let end = |d: &Display| d.handle_gesture(XEvent::XinputGestureSwipeEnd(stroke));
        begin(&shell);
        assert_eq!(end(&shell), Event::Gesture(Gesture::FourDown, w));
        begin(&shell);
        let levels = Some((50, 50));
        settings.set_gesture_test(w, levels)?;
        assert_eq!(end(&shell), Event::Other);
        assert_eq!(shell.gesture_route(), Some(Route::Test(w, 1)));
        begin(&shell);
        settings.set_gesture_test(w, None)?;
        assert_eq!(end(&shell), Event::Other);
        settings.set_gesture_test(w, levels)?;
        begin(&shell);
        settings.set_gesture_test(w, None)?;
        settings.set_gesture_test(w, levels)?;
        assert_eq!(end(&shell), Event::Other);
        begin(&shell);
        assert_eq!(end(&shell), Event::Other);
        shell.conn.get_input_focus()?.reply()?;
        let mut received = Vec::new();
        while let Some(ev) = settings.conn.poll_for_event()? {
            if let XEvent::ClientMessage(e) = ev {
                assert_eq!(e.type_, settings.atoms._MIMSHEL_TRACKPAD_SAMPLE);
                received.push(settings.receive_sample(e.window, e.data.as_data32()));
            }
        }
        let sample = Sample {
            direction: Some(Gesture::FourDown),
            fingers: 4,
            amount: 80,
            threshold: 58,
            outcome: Outcome::Detected,
        };
        assert_eq!(received, [Event::GestureTest(sample)]);
        assert_eq!(settings.receive_sample(w, encode(1, sample)), Event::Other);
        begin(&settings);
        assert_eq!(end(&settings), Event::GestureTest(sample));
        for (focus, x) in [(other, 0), (w, 15)] {
            active(focus)?;
            point(x)?;
            for d in [&shell, &settings] {
                begin(d);
                assert_eq!(end(d), Event::Other);
                let pinch = xi::GesturePinchBeginEvent {
                    sourceid: 11,
                    detail: 2,
                    scale: 32768,
                    ..Default::default()
                };
                d.handle_gesture(XEvent::XinputGesturePinchBegin(pinch));
                d.handle_gesture(XEvent::XinputGesturePinchUpdate(pinch));
                assert_eq!(
                    d.handle_gesture(XEvent::XinputGesturePinchEnd(pinch)),
                    Event::Other
                );
            }
        }
        active(other)?;
        begin(&shell);
        active(w)?;
        assert_eq!(end(&shell), Event::Other);
        settings.set_gesture_test(w, None)?;
        begin(&shell);
        assert_eq!(end(&shell), Event::Gesture(Gesture::FourDown, w));
        Ok(())
    }
}
