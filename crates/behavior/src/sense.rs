//! The library's sense set, for a root or a part.

use bitflags::bitflags;

/// A set of modifier combinations over Shift, Cmd and Alt; Ctrl is not read. A part names one for the presses it
/// claims as its own (`PartBuilder::claims`): a press on a part that picks its item (`Sense::PICKS_ITEM`) with a
/// combination the part does not claim is a press on the item's row, which picks by its rules (Shift extends the
/// range, Cmd toggles). The default claims every modified combination; no part claims the plain press (the item takes
/// it). A part also names one for the modifiers it takes hits under (`PartBuilder::only_with`) and for a cursor it
/// shows while they are held (`PartBuilder::cursor_with`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub struct ModClaims(u8);

impl ModClaims {
    /// No combination.
    pub const NONE: ModClaims = ModClaims(0);
    /// Every combination with at least one modifier.
    pub const MODIFIED: ModClaims = ModClaims(0xfe);
    /// Every combination, the plain one included.
    pub const ANY: ModClaims = ModClaims(0xff);

    const fn bit(mods: craft_keymap::Mods) -> u8 {
        1 << (mods.shift as u8 | (mods.cmd as u8) << 1 | (mods.alt as u8) << 2)
    }

    /// The set with the combination `mods` (Shift, Cmd and Alt) added.
    pub const fn with(self, mods: craft_keymap::Mods) -> ModClaims {
        ModClaims(self.0 | Self::bit(mods))
    }

    /// The set without the combination `mods`.
    pub const fn without(self, mods: craft_keymap::Mods) -> ModClaims {
        ModClaims(self.0 & !Self::bit(mods))
    }

    /// Whether a press with `mods` is claimed.
    pub const fn contains(self, mods: craft_keymap::Mods) -> bool {
        self.0 & Self::bit(mods) != 0
    }
}

impl Default for ModClaims {
    fn default() -> Self {
        ModClaims::MODIFIED
    }
}

bitflags! {
    /// What a root or a part senses. The egui adapter maps the root's sense to egui's.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Sense: u32 {
        /// Hover only.
        const HOVER = 1;
        /// A press released within slop activates.
        const CLICK = 2;
        /// A press that moves past slop drags.
        const DRAG = 4;
        /// A Tab stop.
        const FOCUS = 8;
        /// The whole wheel: horizontal and vertical scroll and zoom go here.
        const WHEEL = 16;
        /// A press on this shape leaves key focus and any draft where they are.
        const KEEP_FOCUS = 32;
        /// A press on this shape moves key focus to its component, and to the part when the part is focusable.
        const TAKE_FOCUS = 64;
        /// The horizontal wheel share, taken without focus or arming; the split rule passes the vertical share on.
        const WHEEL_X = 128;
        /// A middle press that ends within slop is a click the component reads from its press; it never activates.
        /// Without this bit a middle press only captures for a drag.
        const MIDDLE_CLICK = 256;
        /// The vertical wheel share, taken without the other two; the split rule passes the horizontal share and zoom on.
        const WHEEL_Y = 512;
        /// The zoom share (Ctrl or Cmd with the wheel, pinch), taken without scroll; the split rule passes both scroll shares on.
        const WHEEL_ZOOM = 1024;
        /// A secondary press captures the part and its release is reported to it, so a part that senses only a click
        /// still gets its context click, and one that drags drags with the secondary button too. Without this bit the
        /// shape takes no secondary press: it goes to the next shape under it that senses this bit.
        const CONTEXT_CLICK = 2048;
        /// A container root learns of a primary press on its own surface: inside its rect, on its layer, where no
        /// shape takes the press. The root takes no press and no focus by it, so it is no click target.
        const SURFACE = 4096;
        /// A part of an item of a collection: an unmodified primary click on it also picks the item, as a click on the
        /// item's own area does. The part reports its own click as well.
        const PICKS_ITEM = 8192;
        /// The press sets the value under the pointer: it begins a gesture at once, so a press released within slop
        /// is a one-value gesture, not a click. Declared with `DRAG`: a drag moves the value with the pointer.
        /// `Cx::follow_press` runs such a part's gesture.
        const SETS_ON_PRESS = 16384;
        /// A zoom zone: a vertical wheel over the shape zooms the view of the innermost enclosing taker of the zoom
        /// share (a ruler over its time area). The shape takes no wheel share itself.
        const WHEEL_ZOOMS_VIEW = 32768;
        /// The gesture begins at the first move after the press, inside slop, and the value follows the pointer from
        /// there, so it does not jump when the press passes slop. A press released with no move is a click. Declared
        /// with `DRAG` by a part whose click does nothing a drag could be mistaken for (a transform box's handles).
        /// The component begins the gesture from `PressPhase::Held`.
        const FOLLOWS_IN_SLOP = 65536;
        /// A press on this shape that moves past slop is not the shape's: the press passes to the shape ranked under
        /// it that senses a drag, with its start. Released within slop it is the shape's click. Declared with `CLICK`,
        /// without `DRAG`.
        const PASSES_DRAG = 131072;
        /// A part of an item of a collection whose every press phase is the collection's: the press goes on to the
        /// collection at the `Down`, and the part's own component takes none of its phases, so its release runs
        /// nothing in the item (a row's edge band, `EDGE_BAND`).
        const HANDED_ON = 262144;
    }
}

impl Sense {
    /// The bits that make a shape a press candidate.
    pub const PRESS: Sense = Sense::CLICK.union(Sense::DRAG);

    /// The bits that make a shape register a wheel taker.
    pub const WHEELS: Sense = Sense::WHEEL.union(Sense::WHEEL_X).union(Sense::WHEEL_Y).union(Sense::WHEEL_ZOOM).union(Sense::WHEEL_ZOOMS_VIEW);

    /// Whether a press can start on a shape with this sense.
    pub const fn takes_press(self) -> bool {
        self.intersects(Sense::PRESS)
    }
}
