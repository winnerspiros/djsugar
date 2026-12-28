//! Touch, mouse and key events from the activity's input queue, read through the NDK's getters.

use crate::sys;

/// A key's code (`AKEYCODE_*`), the ones the app tells apart named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Keycode(pub i32);

impl Keycode {
    pub const UNKNOWN: Self = Self(0);
    pub const BACK: Self = Self(4);
    pub const DPAD_UP: Self = Self(19);
    pub const DPAD_DOWN: Self = Self(20);
    pub const DPAD_LEFT: Self = Self(21);
    pub const DPAD_RIGHT: Self = Self(22);
    pub const TAB: Self = Self(61);
    pub const SPACE: Self = Self(62);
    pub const ENTER: Self = Self(66);
    pub const DEL: Self = Self(67);
    pub const MEDIA_PLAY_PAUSE: Self = Self(85);
    pub const MEDIA_NEXT: Self = Self(87);
    pub const MEDIA_PREVIOUS: Self = Self(88);
    pub const PAGE_UP: Self = Self(92);
    pub const PAGE_DOWN: Self = Self(93);
    pub const ESCAPE: Self = Self(111);
    pub const FORWARD_DEL: Self = Self(112);
    pub const MOVE_HOME: Self = Self(122);
    pub const MOVE_END: Self = Self(123);
    pub const F1: Self = Self(131);
    pub const NUMPAD_ENTER: Self = Self(160);

    /// F1 to F12 as 1 to 12.
    pub fn function(self) -> Option<u8> {
        if (131..=142).contains(&self.0) { Some((self.0 - 130) as u8) } else { None }
    }
}

/// Modifier keys held (`AMETA_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MetaState(pub i32);

impl MetaState {
    pub fn shift_on(self) -> bool {
        self.0 & 0x01 != 0
    }
    pub fn alt_on(self) -> bool {
        self.0 & 0x02 != 0
    }
    pub fn ctrl_on(self) -> bool {
        self.0 & 0x1000 != 0
    }
    pub fn meta_on(self) -> bool {
        self.0 & 0x10000 != 0
    }
}

/// Mouse and pen buttons held (`AMOTION_EVENT_BUTTON_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ButtonState(pub i32);

impl ButtonState {
    pub fn primary(self) -> bool {
        self.0 & 0x01 != 0
    }
    pub fn secondary(self) -> bool {
        self.0 & 0x02 != 0
    }
    pub fn tertiary(self) -> bool {
        self.0 & 0x04 != 0
    }
    pub fn back(self) -> bool {
        self.0 & 0x08 != 0
    }
    pub fn stylus_primary(self) -> bool {
        self.0 & 0x20 != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionAction {
    Down,
    Up,
    Move,
    Cancel,
    Outside,
    PointerDown,
    PointerUp,
    HoverMove,
    Scroll,
    HoverEnter,
    HoverExit,
    ButtonPress,
    ButtonRelease,
    Other(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Down,
    Up,
    Multiple,
    Other(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolType {
    Unknown,
    Finger,
    Stylus,
    Mouse,
    Eraser,
}

/// The axes the app reads (`AMOTION_EVENT_AXIS_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Vscroll = 9,
    Hscroll = 10,
}

/// One event, alive until it is finished after its handler returns.
#[derive(Debug)]
pub enum InputEvent<'a> {
    Motion(MotionEvent<'a>),
    Key(KeyEvent<'a>),
    Other,
}

#[derive(Debug)]
pub struct MotionEvent<'a>(&'a sys::AInputEvent);

#[derive(Debug)]
pub struct KeyEvent<'a>(&'a sys::AInputEvent);

/// One finger, pen or mouse of a motion event.
#[derive(Debug, Clone, Copy)]
pub struct Pointer<'a> {
    event: &'a sys::AInputEvent,
    index: usize,
}

impl<'a> InputEvent<'a> {
    /// # Safety
    /// `event` is a live event, held for `'a`.
    pub(crate) unsafe fn new(event: &'a sys::AInputEvent) -> Self {
        // SAFETY: a live event.
        match unsafe { sys::AInputEvent_getType(event) } {
            sys::AINPUT_EVENT_TYPE_MOTION => Self::Motion(MotionEvent(event)),
            sys::AINPUT_EVENT_TYPE_KEY => Self::Key(KeyEvent(event)),
            _ => Self::Other,
        }
    }
}

// SAFETY (every getter below): the event is live while the handler borrows it; each index is below the count.
impl<'a> MotionEvent<'a> {
    fn raw_action(&self) -> i32 {
        unsafe { sys::AMotionEvent_getAction(self.0) }
    }

    pub fn action(&self) -> MotionAction {
        match self.raw_action() & 0xff {
            0 => MotionAction::Down,
            1 => MotionAction::Up,
            2 => MotionAction::Move,
            3 => MotionAction::Cancel,
            4 => MotionAction::Outside,
            5 => MotionAction::PointerDown,
            6 => MotionAction::PointerUp,
            7 => MotionAction::HoverMove,
            8 => MotionAction::Scroll,
            9 => MotionAction::HoverEnter,
            10 => MotionAction::HoverExit,
            11 => MotionAction::ButtonPress,
            12 => MotionAction::ButtonRelease,
            other => MotionAction::Other(other),
        }
    }

    /// Which pointer a pointer-down or -up is of.
    pub fn pointer_index(&self) -> usize {
        ((self.raw_action() & 0xff00) >> 8) as usize
    }

    pub fn pointer_count(&self) -> usize {
        unsafe { sys::AMotionEvent_getPointerCount(self.0) }
    }

    pub fn pointer_at_index(&self, index: usize) -> Pointer<'a> {
        Pointer { event: self.0, index: index.min(self.pointer_count().saturating_sub(1)) }
    }

    pub fn pointers(&self) -> impl Iterator<Item = Pointer<'a>> + use<'a> {
        let event = self.0;
        (0..self.pointer_count()).map(move |index| Pointer { event, index })
    }

    pub fn meta_state(&self) -> MetaState {
        MetaState(unsafe { sys::AMotionEvent_getMetaState(self.0) })
    }

    pub fn button_state(&self) -> ButtonState {
        ButtonState(unsafe { sys::AMotionEvent_getButtonState(self.0) })
    }

    /// When it happened, in ns of the monotonic clock.
    pub fn event_time(&self) -> i64 {
        unsafe { sys::AMotionEvent_getEventTime(self.0) }
    }
}

// SAFETY (every getter below): as for MotionEvent.
impl Pointer<'_> {
    pub fn pointer_id(&self) -> i32 {
        unsafe { sys::AMotionEvent_getPointerId(self.event, self.index) }
    }

    pub fn x(&self) -> f32 {
        unsafe { sys::AMotionEvent_getX(self.event, self.index) }
    }

    pub fn y(&self) -> f32 {
        unsafe { sys::AMotionEvent_getY(self.event, self.index) }
    }

    pub fn axis_value(&self, axis: Axis) -> f32 {
        unsafe { sys::AMotionEvent_getAxisValue(self.event, axis as i32, self.index) }
    }

    pub fn tool_type(&self) -> ToolType {
        match unsafe { sys::AMotionEvent_getToolType(self.event, self.index) } {
            1 => ToolType::Finger,
            2 => ToolType::Stylus,
            3 => ToolType::Mouse,
            4 => ToolType::Eraser,
            _ => ToolType::Unknown,
        }
    }
}

// SAFETY (every getter below): as for MotionEvent.
impl KeyEvent<'_> {
    pub fn action(&self) -> KeyAction {
        match unsafe { sys::AKeyEvent_getAction(self.0) } {
            0 => KeyAction::Down,
            1 => KeyAction::Up,
            2 => KeyAction::Multiple,
            other => KeyAction::Other(other),
        }
    }

    pub fn key_code(&self) -> Keycode {
        Keycode(unsafe { sys::AKeyEvent_getKeyCode(self.0) })
    }

    pub fn meta_state(&self) -> MetaState {
        MetaState(unsafe { sys::AKeyEvent_getMetaState(self.0) })
    }

    pub fn repeat_count(&self) -> i32 {
        unsafe { sys::AKeyEvent_getRepeatCount(self.0) }
    }

    pub fn device_id(&self) -> i32 {
        unsafe { sys::AInputEvent_getDeviceId(self.0) }
    }

    /// When the key went down, in ns; 0 from keyboards that give no times.
    pub fn down_time(&self) -> i64 {
        unsafe { sys::AKeyEvent_getDownTime(self.0) }
    }

    pub fn event_time(&self) -> i64 {
        unsafe { sys::AKeyEvent_getEventTime(self.0) }
    }
}
