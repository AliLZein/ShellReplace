/// Capture mode selected on the top pill bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Region,
    Window,
    Full,
}

/// Inline annotation tool on the floating selection action bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tool {
    Pen,
    Rect,
    Ellipse,
    Arrow,
    Text,
    Blur,
    Redact,
}

/// Action on the top capture pill bar (Photo | Video, Region | Window | Full, Close).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TopAction {
    Video(bool), // what the selection becomes: false a picture, true a recording
    Mode(Mode),
    Close,
}

/// Action on the floating selection toolbar (Icons + Labels).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SelAction {
    Tool(Tool),
    Undo,
    Scroll,
    Pin,
    Edit,
    Save,
    Ocr,
    Copy,
    Clear,
    Sound, // Video: record what the computer plays too
    Mic,   // Video: record the microphone too
    Record,
}

/// Resize handle around the active crop selection (4 corners + 4 edges).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Handle {
    NW,
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
}

/// Active mouse drag state on the overlay.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DragKind {
    New(i32, i32),
    Move { start: (i32, i32), orig: Rect },
    Resize { handle: Handle, orig: Rect },
}

/// Axis-aligned pixel rectangle (right/bottom exclusive), in overlay-local coordinates.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Sub-pixel floating-point rectangle for smooth anti-aliased GDI+ animations.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    pub(crate) fn w(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    pub(crate) fn h(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }
}

impl Rect {
    pub(crate) fn from_corners(a: (i32, i32), b: (i32, i32)) -> Self {
        Self { left: a.0.min(b.0), top: a.1.min(b.1), right: a.0.max(b.0), bottom: a.1.max(b.1) }
    }

    pub(crate) fn w(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub(crate) fn h(self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub(crate) fn contains(self, pt: (i32, i32)) -> bool {
        pt.0 >= self.left && pt.0 < self.right && pt.1 >= self.top && pt.1 < self.bottom
    }

    pub(crate) fn intersects(self, other: Rect) -> bool {
        self.left < other.right && self.right > other.left && self.top < other.bottom && self.bottom > other.top
    }

    pub(crate) fn offset(self, dx: i32, dy: i32) -> Self {
        Self { left: self.left + dx, top: self.top + dy, right: self.right + dx, bottom: self.bottom + dy }
    }

    pub(crate) fn clamp_to(self, bounds: Rect) -> Self {
        let left = self.left.clamp(bounds.left, bounds.right);
        let top = self.top.clamp(bounds.top, bounds.bottom);
        let right = self.right.clamp(left, bounds.right);
        let bottom = self.bottom.clamp(top, bounds.bottom);
        Self { left, top, right, bottom }
    }
}

/// One inline annotation stroke recorded in overlay-local coordinates.
#[derive(Clone, Debug)]
pub(crate) enum Stroke {
    Pen(Vec<(i32, i32)>),
    Rect((i32, i32), (i32, i32)),
    Ellipse((i32, i32), (i32, i32)),
    Arrow((i32, i32), (i32, i32)),
    Text((i32, i32), String),
    Blur((i32, i32), (i32, i32)),
    Redact((i32, i32), (i32, i32), std::hash::RandomState),
}

impl Stroke {
    pub(crate) fn begin(tool: Tool, p: (i32, i32)) -> Self {
        match tool {
            Tool::Pen => Self::Pen(vec![p]),
            Tool::Rect => Self::Rect(p, p),
            Tool::Ellipse => Self::Ellipse(p, p),
            Tool::Arrow => Self::Arrow(p, p),
            Tool::Text => Self::Text(p, String::new()),
            Tool::Blur => Self::Blur(p, p),
            Tool::Redact => Self::Redact(p, p, std::hash::RandomState::new()),
        }
    }

    /// `extend` with Shift held: a square, a circle, an arrow in one of eight directions.
    pub(crate) fn extend_even(&mut self, p: (i32, i32)) {
        let (Self::Rect(a, _) | Self::Ellipse(a, _) | Self::Arrow(a, _)) = *self else { return self.extend(p) };
        let (dx, dy) = (p.0 - a.0, p.1 - a.1);
        let long = dx.abs().max(dy.abs());
        // an arrow nearer to an axis than to a diagonal lies on the axis (tan 22.5 degrees = 0.414)
        let flat = matches!(self, Self::Arrow(..)) && dx.abs().min(dy.abs()) * 1000 < long * 414;
        let side = |own: i32, other: i32| if flat && own.abs() < other.abs() { 0 } else if own < 0 { -long } else { long };
        self.extend((a.0 + side(dx, dy), a.1 + side(dy, dx)));
    }

    pub(crate) fn extend(&mut self, p: (i32, i32)) {
        match self {
            Self::Ellipse(_, b) => *b = p,
            Self::Pen(v) => v.push(p),
            Self::Rect(_, b) | Self::Arrow(_, b) | Self::Blur(_, b) => *b = p,
            Self::Text(..) => {}
            Self::Redact(_, b, _) => *b = p,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TopBarLayout {
    pub bar: Rect,
    pub items: [(TopAction, Rect); 6],
    pub seps: [i32; 2],
}

impl TopBarLayout {
    pub(crate) fn offset_y(self, dy: i32) -> Self {
        if dy == 0 {
            return self;
        }
        let mut items = self.items;
        for (_, r) in &mut items {
            *r = r.offset(0, dy);
        }
        Self { bar: self.bar.offset(0, dy), items, seps: self.seps }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SelBarLayout {
    pub bar: Rect,
    pub items: Vec<(SelAction, Rect)>,
    pub seps: [i32; 2],
    pub above: bool,
}

impl SelBarLayout {
    pub(crate) fn offset_y(mut self, dy: i32) -> Self {
        if dy == 0 {
            return self;
        }
        self.bar = self.bar.offset(0, dy);
        for (_, r) in &mut self.items {
            *r = r.offset(0, dy);
        }
        self
    }
}
