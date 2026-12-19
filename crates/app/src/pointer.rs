//! What kind of pointer a touch of the screen is, by the tool Android says made it and the buttons it holds: a
//! finger, or one precise pointer (a mouse, the S Pen's tip or its eraser end) taken as the mouse is.

/// The tool Android says a pointer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Finger,
    Pen,
    Eraser,
    Mouse,
    Other,
}

/// The buttons held as a pointer goes down or a button is pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buttons {
    pub primary: bool,
    pub secondary: bool,
    pub middle: bool,
    pub back: bool,
    /// The pen's side button (Android's first stylus button).
    pub pen_side: bool,
}

/// What a press of a precise pointer does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// A tap or a drag, as a finger's.
    Main,
    /// The menu a long press gives.
    Context,
    /// Back, as the phone's own.
    Back,
    /// Taken and let go, doing nothing.
    Ignored,
}

/// One pointer of its own, moved and hovered as the mouse is: never one of the fingers a pinch or a palm is
/// counted from. The eraser end draws nothing in this app, so it points as the tip does.
pub fn precise(tool: Tool) -> bool {
    matches!(tool, Tool::Pen | Tool::Eraser | Tool::Mouse)
}

/// What a press with these buttons does. Pressure is never asked: a light pen tap is a tap.
pub fn click(tool: Tool, b: Buttons) -> Click {
    let pen = matches!(tool, Tool::Pen | Tool::Eraser);
    if (b.secondary && !b.primary) || (pen && b.pen_side) {
        Click::Context
    } else if b.back {
        Click::Back
    } else if b.middle && !b.primary {
        Click::Ignored
    } else {
        Click::Main
    }
}

/// Whether a finger going down is taken: not while the pen is on the glass, as the hand holding it rests there.
pub fn finger_taken(pen_down: bool) -> bool {
    !pen_down
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pen_and_the_mouse_point_and_fingers_do_not() {
        assert!(precise(Tool::Mouse) && precise(Tool::Pen) && precise(Tool::Eraser));
        assert!(!precise(Tool::Finger) && !precise(Tool::Other));
    }

    #[test]
    fn buttons_map_to_what_a_press_does() {
        let none = Buttons::default();
        let main = Buttons { primary: true, ..none };
        let right = Buttons { secondary: true, ..none };
        let side = Buttons { pen_side: true, ..none };
        assert_eq!(click(Tool::Mouse, main), Click::Main);
        assert_eq!(click(Tool::Mouse, right), Click::Context, "a right click is the long press's menu");
        assert_eq!(click(Tool::Mouse, Buttons { primary: true, ..right }), Click::Main, "a drag with both held");
        assert_eq!(click(Tool::Mouse, Buttons { back: true, ..none }), Click::Back);
        assert_eq!(click(Tool::Mouse, Buttons { middle: true, ..none }), Click::Ignored);
        assert_eq!(click(Tool::Pen, none), Click::Main, "a pen tap holds no button");
        assert_eq!(click(Tool::Pen, side), Click::Context, "the pen's side button is a right click");
        assert_eq!(click(Tool::Eraser, side), Click::Context);
        assert_eq!(click(Tool::Eraser, none), Click::Main, "the eraser end taps as the tip does");
        assert_eq!(click(Tool::Mouse, side), Click::Main, "a stylus button means nothing on a mouse");
    }

    #[test]
    fn a_resting_hand_is_not_a_touch_while_the_pen_is_down() {
        assert!(finger_taken(false));
        assert!(!finger_taken(true));
    }
}
