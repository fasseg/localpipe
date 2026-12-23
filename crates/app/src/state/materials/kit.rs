//! Walls, floors and other pieces that fit together on a grid.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use lp_core::material::{BASE_COLOR, NORMAL, ORM, Piece, output};
use lp_core::{Job, JobId, ParamValue};

use super::item::Item;
use crate::state::number;

/// Outputs of the job: a small building made of the pieces, and every piece side by side.
pub const SAMPLE: &str = "sample";
pub const ALL_PIECES: &str = "pieces";

/// All in metres.
const GRIDS: RangeInclusive<f64> = 0.5..=20.0;
const HEIGHTS: RangeInclusive<f64> = 1.0..=20.0;
const THICKNESSES: RangeInclusive<f64> = 0.02..=2.0;
pub const USUAL_GRIDS: [&str; 4] = ["1", "2", "3", "4"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Step {
    /// The materials.
    #[default]
    Cover,
    Pieces,
    Export,
}

impl Step {
    pub const ALL: [Self; 3] = [Self::Cover, Self::Pieces, Self::Export];
}

/// The point that a game engine places a piece by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pivot {
    #[default]
    Corner,
    Center,
}

impl Pivot {
    fn id(self) -> &'static str {
        match self {
            Self::Corner => "corner",
            Self::Center => "center",
        }
    }
}

/// What is covered with a material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Walls,
    Floors,
}

impl Part {
    fn word(self) -> &'static str {
        match self {
            Self::Walls => "wall",
            Self::Floors => "floor",
        }
    }

    /// The material that a finished job used for it, relative to the library.
    pub fn material(self, job: &Job) -> Option<&str> {
        Item::of(job)?.text(&format!("{}_{BASE_COLOR}", self.word()))
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Name(String),
    Grid(String),
    Height(String),
    Thickness(String),
    Pivot(Pivot),
    Toggle(Piece),
    AllPieces(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Kit {
    pub walls: Option<JobId>,
    /// The walls' material is used if there is none.
    pub floors: Option<JobId>,
    pub name: String,
    /// The numbers are kept as they were typed.
    pub grid: String,
    pub height: String,
    pub thickness: String,
    pub pivot: Pivot,
    /// In the order of [`Piece::ALL`].
    pub pieces: Vec<Piece>,
}

impl Default for Kit {
    fn default() -> Self {
        Self {
            walls: None,
            floors: None,
            name: String::new(),
            // Stairs are one step long, and on 4 m a character can walk up a storey of 3 m.
            grid: "4".into(),
            height: "3".into(),
            thickness: "0.2".into(),
            pivot: Pivot::default(),
            pieces: Piece::ALL.into(),
        }
    }
}

impl Kit {
    pub fn update(&mut self, message: Message) {
        match message {
            Message::Name(text) => self.name = number::name(&text),
            Message::Grid(text) => self.grid = number::typed(&text),
            Message::Height(text) => self.height = number::typed(&text),
            Message::Thickness(text) => self.thickness = number::typed(&text),
            Message::Pivot(pivot) => self.pivot = pivot,
            Message::Toggle(piece) => {
                let had = self.pieces.contains(&piece);
                let wanted = |other: &Piece| {
                    if *other == piece { !had } else { self.pieces.contains(other) }
                };
                self.pieces = Piece::ALL.into_iter().filter(wanted).collect();
            }
            Message::AllPieces(all) => {
                self.pieces = if all { Piece::ALL.into() } else { Vec::new() };
            }
        }
    }

    pub fn file_name(&self) -> String {
        number::file(&self.name, "pieces")
    }

    /// These are `None` if they are not sensible.
    pub fn grid(&self) -> Option<f64> {
        number::parse(&self.grid, GRIDS)
    }

    pub fn height(&self) -> Option<f64> {
        number::parse(&self.height, HEIGHTS)
    }

    /// At most half of the grid and of the height, or there is no room between two of them.
    pub fn thickness(&self) -> Option<f64> {
        let thickness = number::parse(&self.thickness, THICKNESSES)?;
        let fits = |size: Option<f64>| size.is_none_or(|size| thickness <= size / 2.0);
        (fits(self.grid()) && fits(self.height())).then_some(thickness)
    }

    /// The steepest way up among the chosen pieces, in degrees.
    pub fn slope(&self, grid: f64) -> Option<f64> {
        let height = self.height()?;
        self.pieces.iter().filter_map(|piece| piece.slope(grid, height)).reduce(f64::max)
    }

    /// `None` if a number or a file is missing.
    pub fn params(
        &self,
        walls: &Job,
        floors: Option<&Job>,
    ) -> Option<BTreeMap<String, ParamValue>> {
        let pieces: Vec<&str> = self.pieces.iter().map(|piece| piece.id()).collect();
        let text = |text: &str| ParamValue::Text(text.to_owned());
        let mut params: BTreeMap<String, ParamValue> = [
            ("name", text(&self.file_name())),
            ("grid", ParamValue::Float(self.grid()?)),
            ("height", ParamValue::Float(self.height()?)),
            ("thickness", ParamValue::Float(self.thickness()?)),
            ("pivot", text(self.pivot.id())),
            ("pieces", text(&pieces.join(","))),
        ]
        .map(|(name, value)| (name.to_owned(), value))
        .into();
        for (part, job) in [(Part::Walls, Some(walls)), (Part::Floors, floors)] {
            let Some(job) = job else { continue };
            let word = part.word();
            for map in [BASE_COLOR, NORMAL, ORM] {
                let file = output(job, map)?.to_string_lossy();
                params.insert(format!("{word}_{map}"), text(&file));
            }
            let size = Item::of(job)?.number("size")?;
            params.insert(format!("{word}_size"), ParamValue::Float(size));
        }
        Some(params)
    }

    /// The settings that `job` was made with, without the materials.
    pub fn from_job(job: &Job) -> Self {
        let usual = Self::default();
        let Some(item) = Item::of(job) else { return usual };
        let metres =
            |name, usual| item.number(name).map_or(usual, |metres: f64| metres.to_string());
        let center = item.text("pivot") == Some(Pivot::Center.id());
        let pieces = item.text("pieces").map(|ids| ids.split(',').filter_map(Piece::from_id));
        Self {
            name: number::name(&job.spec.title),
            grid: metres("grid", usual.grid),
            height: metres("height", usual.height),
            thickness: metres("thickness", usual.thickness),
            pivot: if center { Pivot::Center } else { Pivot::Corner },
            pieces: pieces.map_or(usual.pieces, Iterator::collect),
            ..Self::default()
        }
    }
}

/// How wide a texture of `size` metres becomes, so that a whole number of repeats fits between
/// two grid lines.
pub fn fitted(size: f64, grid: f64) -> f64 {
    grid / (grid / size).round().max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textures_are_adjusted_to_the_grid() {
        assert_eq!(fitted(1.2, 2.0), 1.0);
        assert_eq!(fitted(1.0, 3.0), 1.0);
        assert_eq!(fitted(4.0, 2.0), 2.0, "at least one repeat");
        assert!((fitted(0.7, 2.0) - 2.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn walls_leave_room_between_them() {
        let mut kit = Kit::default();
        kit.update(Message::Thickness("0,5".into()));
        assert_eq!(kit.thickness(), Some(0.5));
        kit.update(Message::Grid("0.8".into()));
        assert_eq!((kit.grid(), kit.thickness()), (Some(0.8), None));
    }

    #[test]
    fn pieces_keep_their_order() {
        let mut kit = Kit::default();
        kit.update(Message::AllPieces(false));
        for piece in [Piece::Stairs, Piece::Wall, Piece::Post, Piece::Post] {
            kit.update(Message::Toggle(piece));
        }
        assert_eq!(kit.pieces, [Piece::Wall, Piece::Stairs]);
    }
}
