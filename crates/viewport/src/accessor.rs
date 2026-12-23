//! Reads the numbers of a mesh out of the data block of a GLB. A file can claim anything about
//! where its numbers are, so every place is checked before it is read.

use gltf::accessor::{Accessor, DataType};
use gltf::buffer::Source;

use crate::LoadError;
use crate::load::{damaged, invalid};

/// Groups of `N` numbers, such as positions. Whole numbers that stand for fractions are
/// turned into them.
pub fn floats<const N: usize>(
    accessor: &Accessor<'_>,
    blob: &[u8],
) -> Result<Vec<[f32; N]>, LoadError> {
    let kind = accessor.data_type();
    let fraction = accessor.normalized();
    let number = |bytes: &[u8]| match (kind, fraction) {
        (DataType::F32, _) => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        (DataType::U8, true) => f32::from(bytes[0]) / 255.0,
        (DataType::I8, true) => (f32::from(bytes[0] as i8) / 127.0).max(-1.0),
        (DataType::U16, true) => f32::from(u16::from_le_bytes([bytes[0], bytes[1]])) / 65535.0,
        (DataType::I16, true) => {
            (f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32767.0).max(-1.0)
        }
        (DataType::U8, false) => f32::from(bytes[0]),
        (DataType::I8, false) => f32::from(bytes[0] as i8),
        (DataType::U16, false) => f32::from(u16::from_le_bytes([bytes[0], bytes[1]])),
        (DataType::I16, false) => f32::from(i16::from_le_bytes([bytes[0], bytes[1]])),
        (DataType::U32, _) => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32,
    };
    let width = kind.size();
    let groups = elements(accessor, blob, N)?
        .map(|group| std::array::from_fn(|index| number(&group[index * width..][..width])));
    Ok(groups.collect())
}

/// The corners of triangles as numbers of vertices.
pub fn indices(accessor: &Accessor<'_>, blob: &[u8]) -> Result<Vec<u32>, LoadError> {
    let kind = accessor.data_type();
    let groups = elements(accessor, blob, 1)?;
    match kind {
        DataType::U8 => Ok(groups.map(|bytes| u32::from(bytes[0])).collect()),
        DataType::U16 => {
            Ok(groups.map(|bytes| u32::from(u16::from_le_bytes([bytes[0], bytes[1]]))).collect())
        }
        DataType::U32 => Ok(groups
            .map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
            .collect()),
        _ => Err(damaged()),
    }
}

/// The bytes of every element, each with `numbers` numbers.
fn elements<'a>(
    accessor: &Accessor<'_>,
    blob: &'a [u8],
    numbers: usize,
) -> Result<impl Iterator<Item = &'a [u8]> + use<'a>, LoadError> {
    if accessor.sparse().is_some() {
        return Err(invalid("it stores its shape in a way that is not supported (sparse data)"));
    }
    let view = accessor.view().ok_or_else(damaged)?;
    if !matches!(view.buffer().source(), Source::Bin) || view.buffer().index() != 0 {
        return Err(invalid(
            "it keeps its data in other files. Only a GLB that contains everything works",
        ));
    }
    if accessor.dimensions().multiplicity() != numbers {
        return Err(damaged());
    }
    let size = accessor.data_type().size() * numbers;
    let step = view.stride().unwrap_or(size);
    let count = accessor.count();

    // Without overflow, even for numbers made up to cause one.
    let end = view.offset().checked_add(view.length()).filter(|end| *end <= blob.len());
    let start = view.offset().checked_add(accessor.offset());
    let needed = match count.checked_sub(1) {
        Some(steps) => steps.checked_mul(step).and_then(|bytes| bytes.checked_add(size)),
        None => Some(0),
    };
    let fits = match (start, needed, end) {
        (Some(start), Some(needed), Some(end)) => {
            start.checked_add(needed).is_some_and(|last| last <= end)
        }
        _ => false,
    };
    if step < size || !fits {
        return Err(damaged());
    }
    let start = start.unwrap_or_default();
    Ok((0..count).map(move |index| &blob[start + index * step..][..size]))
}
