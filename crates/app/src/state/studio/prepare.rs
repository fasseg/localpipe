//! Step 4: what a game engine needs to know about the model.

use std::collections::BTreeMap;

use lp_core::asset::file_name;
use lp_core::{Job, ParamValue};

use super::asset::Asset;
use crate::state::number;

/// Usual limits, from small things in the background to the hero of the game.
pub const TRIANGLES: [(&str, u32); 5] =
    [("2K", 2_000), ("5K", 5_000), ("10K", 10_000), ("20K", 20_000), ("50K", 50_000)];
/// Less does not make a simpler model, and more is of no use in a game.
const TRIANGLE_LIMITS: std::ops::RangeInclusive<u32> = 48..=5_000_000;
/// Most objects lose their shape below this.
const FEW_TRIANGLES: u32 = 1_000;
pub const LEVELS: std::ops::RangeInclusive<u32> = 1..=4;
pub const PIECES: std::ops::RangeInclusive<u32> = 2..=32;
pub const TURNS: [i64; 4] = [0, 90, 180, 270];
/// Degrees to each side. Nothing that was made from a picture leans further.
pub const TILT: i32 = 45;
/// In metres.
const SIZES: std::ops::RangeInclusive<f64> = 0.001..=1000.0;
const GRIDS: std::ops::RangeInclusive<f64> = 0.01..=100.0;
/// A side is stretched to a whole number of grid steps if that changes it by at most this share.
const STRETCH: f32 = 0.25;

/// What the object is, which decides about the description and sensible sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Prop,
    Character,
    Piece,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Prop, Self::Character, Self::Piece];

    /// Id of the preset that describes it to the image model.
    pub fn preset(self) -> &'static str {
        match self {
            Self::Prop => "prop",
            Self::Character => "character-sheet",
            Self::Piece => "building-piece",
        }
    }

    pub fn of_preset(id: Option<&str>) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| Some(kind.preset()) == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Prop => "Prop",
            Self::Character => "Character",
            Self::Piece => "Building",
        }
    }
}

macro_rules! choice {
    ($(#[$about:meta])* $name:ident { $($(#[$note:meta])* $variant:ident = $id:literal),* $(,)? }) => {
        $(#[$about])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($(#[$note])* $variant),* }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),*];

            /// The word in the job.
            pub fn id(self) -> &'static str {
                match self { $(Self::$variant => $id),* }
            }

            fn of(id: Option<&str>) -> Option<Self> {
                Self::ALL.iter().copied().find(|value| Some(value.id()) == id)
            }
        }
    };
}

choice! {
    Axis { Height = "height", Longest = "longest" }
}
choice! {
    /// The point that a game engine places and turns the model around.
    Pivot { Bottom = "bottom", Center = "center", Corner = "corner", Keep = "keep" }
}
choice! {
    /// Simple invisible shapes that decide what the model bumps into.
    Collision { None = "none", Box = "box", Hull = "hull", Pieces = "pieces" }
}

#[derive(Debug, Clone)]
pub enum Message {
    Name(String),
    Size(String),
    Axis(Axis),
    Tilt(i32),
    Turn(i64),
    Pivot(Pivot),
    Grid(String),
    Triangles(String),
    Levels(u32),
    Collision(Collision),
    Pieces(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prepare {
    pub name: String,
    /// In metres, as it was typed.
    pub size: String,
    pub axis: Axis,
    /// Degrees that its top is moved towards the front.
    pub tilt: i32,
    pub turn: i64,
    pub pivot: Pivot,
    /// Metres between two grid lines, as it was typed. Empty if it does not have to fit one.
    pub grid: String,
    /// As it was typed.
    pub triangles: String,
    pub levels: u32,
    pub collision: Collision,
    pub pieces: u32,
}

impl Default for Prepare {
    fn default() -> Self {
        Self::usual(Kind::default(), "")
    }
}

impl Prepare {
    /// What fits most objects of this kind.
    pub fn usual(kind: Kind, title: &str) -> Self {
        let (size, axis, triangles, collision) = match kind {
            Kind::Prop => ("0.5", Axis::Longest, 10_000, Collision::Hull),
            // Game engines bring a capsule for characters.
            Kind::Character => ("1.8", Axis::Height, 30_000, Collision::None),
            Kind::Piece => ("3", Axis::Height, 20_000, Collision::Pieces),
        };
        Self {
            name: file_name(title),
            size: size.into(),
            axis,
            tilt: 0,
            turn: 0,
            pivot: Pivot::Bottom,
            grid: String::new(),
            triangles: triangles.to_string(),
            levels: 3,
            collision,
            pieces: 8,
        }
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Name(text) => self.name = number::name(&text),
            Message::Size(text) => self.size = number::typed(&text),
            Message::Grid(text) => self.grid = number::typed(&text),
            Message::Axis(axis) => self.axis = axis,
            Message::Tilt(degrees) => self.tilt = degrees.clamp(-TILT, TILT),
            Message::Turn(degrees) => self.turn = degrees.rem_euclid(360),
            Message::Pivot(pivot) => self.pivot = pivot,
            Message::Triangles(text) => {
                self.triangles = text.chars().filter(char::is_ascii_digit).take(7).collect();
            }
            Message::Levels(levels) => self.levels = levels.clamp(*LEVELS.start(), *LEVELS.end()),
            Message::Collision(collision) => self.collision = collision,
            Message::Pieces(pieces) => self.pieces = pieces.clamp(*PIECES.start(), *PIECES.end()),
        }
    }

    /// The name that files and meshes get.
    pub fn file_name(&self) -> String {
        file_name(&self.name)
    }

    /// `None` if it is no sensible size.
    pub fn metres(&self) -> Option<f64> {
        number::parse(&self.size, SIZES)
    }

    /// 0 without a grid, and `None` if it is no sensible distance.
    pub fn grid(&self) -> Option<f64> {
        if self.grid.is_empty() { Some(0.0) } else { number::parse(&self.grid, GRIDS) }
    }

    /// `None` if it is no sensible number.
    pub fn triangle_limit(&self) -> Option<u32> {
        self.triangles.parse().ok().filter(|count| TRIANGLE_LIMITS.contains(count))
    }

    pub fn has_few_triangles(&self) -> bool {
        self.triangle_limit().is_some_and(|count| count < FEW_TRIANGLES)
    }

    /// "1.8 m high"
    pub fn size_text(&self) -> String {
        let along = if self.axis == Axis::Height { "high" } else { "long" };
        format!("{} m {along}", self.size)
    }

    /// Width, height and depth of a model with these proportions. `None` if that depends on more.
    pub fn scaled(&self, [width, height, depth]: [f32; 3]) -> Option<[f32; 3]> {
        if self.tilt != 0 {
            return None;
        }
        let along = if self.axis == Axis::Height { height } else { width.max(height).max(depth) };
        let scale = self.metres()? as f32 / along.max(f32::EPSILON);
        let turned = self.turn % 180 != 0;
        let (width, depth) = if turned { (depth, width) } else { (width, depth) };
        let grid = self.grid().unwrap_or(0.0) as f32;
        Some([width, height, depth].map(|side| on_grid(side * scale, grid)))
    }

    /// `None` if a number cannot be used.
    pub fn params(&self, model: &str) -> Option<BTreeMap<String, ParamValue>> {
        let text = |value: &str| ParamValue::Text(value.to_owned());
        let whole = |value: u32| ParamValue::Int(value.into());
        let grid = self.grid()?;
        // Models from before there was a grid or a tilt must still count as made with these settings.
        let grid = (grid > 0.0).then_some(("grid", ParamValue::Float(grid)));
        let tilt = (self.tilt != 0).then_some(("tilt", ParamValue::Float(self.tilt.into())));
        let params = [
            ("model", text(model)),
            ("name", text(&self.file_name())),
            ("size", ParamValue::Float(self.metres()?)),
            ("size_axis", text(self.axis.id())),
            ("turn", ParamValue::Int(self.turn)),
            ("pivot", text(self.pivot.id())),
            ("triangles", whole(self.triangle_limit()?)),
            ("levels", whole(self.levels)),
            ("collision", text(self.collision.id())),
            ("pieces", whole(self.pieces)),
        ];
        let params = params.into_iter().chain(grid).chain(tilt);
        Some(params.map(|(name, value)| (name.to_owned(), value)).collect())
    }

    /// Whether the same model has the same size and place with both settings.
    pub fn stands_like(&self, other: &Self) -> bool {
        let place =
            |form: &Self| (form.metres(), form.axis, form.tilt, form.turn, form.pivot, form.grid());
        place(self) == place(other)
    }

    /// The settings that `job` was made with.
    pub fn from_job(job: &Job) -> Self {
        let usual = Self::default();
        let Some(asset) = Asset::of(job) else { return usual };
        let whole =
            |name, usual| asset.whole(name).and_then(|v| u32::try_from(v).ok()).unwrap_or(usual);
        Self {
            name: asset.text("name").map_or(usual.name, str::to_owned),
            size: asset.number("size").map_or(usual.size, |size| size.to_string()),
            axis: Axis::of(asset.text("size_axis")).unwrap_or(usual.axis),
            tilt: asset.number("tilt").map_or(usual.tilt, |tilt| tilt.round() as i32),
            turn: asset.whole("turn").unwrap_or(usual.turn),
            pivot: Pivot::of(asset.text("pivot")).unwrap_or(usual.pivot),
            grid: match asset.number("grid") {
                Some(grid) if grid > 0.0 => grid.to_string(),
                _ => String::new(),
            },
            triangles: asset.whole("triangles").map_or(usual.triangles, |count| count.to_string()),
            levels: whole("levels", usual.levels),
            collision: Collision::of(asset.text("collision")).unwrap_or(usual.collision),
            pieces: whole("pieces", usual.pieces),
        }
    }
}

/// The length of a side after it was fitted to a grid.
fn on_grid(side: f32, grid: f32) -> f32 {
    if grid <= 0.0 {
        return side;
    }
    let fitted = (side / grid).round().max(1.0) * grid;
    if (fitted - side).abs() <= side * STRETCH { fitted } else { side }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_can_be_typed_with_a_comma() {
        let with = |size: &str| Prepare { size: size.into(), ..Prepare::default() };
        assert_eq!(with("0,35").metres(), Some(0.35));
        for wrong in ["", ".", "0", "9999", "1.2.3"] {
            assert_eq!(with(wrong).metres(), None, "{wrong}");
        }
    }

    #[test]
    fn the_result_is_known_before_it_is_made() {
        let mut form = Prepare::usual(Kind::Character, "");
        assert_eq!(form.scaled([0.5, 1.0, 0.25]), Some([0.9, 1.8, 0.45]));
        form.update(Message::Turn(90));
        assert_eq!(form.scaled([0.5, 1.0, 0.25]), Some([0.45, 1.8, 0.9]));
        form.update(Message::Tilt(10));
        assert_eq!(form.scaled([0.5, 1.0, 0.25]), None);
    }

    #[test]
    fn a_tilt_is_only_sent_if_there_is_one() {
        let mut form = Prepare::default();
        assert!(!form.params("a.glb").unwrap().contains_key("tilt"));
        form.update(Message::Tilt(-90));
        assert_eq!(form.params("a.glb").unwrap()["tilt"], ParamValue::Float(-45.0));
        assert!(!form.stands_like(&Prepare::default()));
    }

    #[test]
    fn sides_close_to_the_grid_are_stretched_to_it() {
        let mut form = Prepare::usual(Kind::Piece, "");
        form.update(Message::Grid("1".into()));
        assert_eq!(form.params("a.glb").unwrap()["grid"], ParamValue::Float(1.0));
        form.update(Message::Grid(String::new()));
        assert!(!form.params("a.glb").unwrap().contains_key("grid"));
        form.update(Message::Grid("0".into()));
        assert_eq!(form.params("a.glb"), None);
        // The depth is too far from one step.
        assert_eq!([1.8, 3.0, 0.3].map(|side| on_grid(side, 1.0)), [2.0, 3.0, 0.3]);
        assert_eq!(on_grid(0.8, 1.0), 1.0);
    }
}
