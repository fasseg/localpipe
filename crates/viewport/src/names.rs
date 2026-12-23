//! What the name of a mesh says about its purpose; see `lp_core::asset` for the rules.

/// The purpose of a mesh in a model that was made ready for games.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A level of detail; 0 is the most detailed one.
    Level(u32),
    /// A collision shape with its number.
    Collision(u32),
}

/// Reads `<name>_LOD<n>` and `<name>_COL_<n>`. Programs that keep two things with the same name
/// apart by a number after a dot (`chest_LOD1.001`) are understood as well. `None` for any
/// other name, which then is an ordinary part of the model.
pub fn role(name: &str) -> Option<Role> {
    let name = match name.rsplit_once('.') {
        Some((before, copy)) if is_number(copy) => before,
        _ => name,
    };
    let digits = name.len() - name.bytes().rev().take_while(u8::is_ascii_digit).count();
    let (stem, number) = name.split_at(digits);
    let number: u32 = number.parse().ok()?;
    if let Some(before) = stem.strip_suffix("_LOD") {
        return (!before.is_empty()).then_some(Role::Level(number));
    }
    let before = stem.strip_suffix("_COL_")?;
    (!before.is_empty()).then_some(Role::Collision(number))
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_and_collision_shapes_are_recognised() {
        assert_eq!(role("rusty_lantern_LOD0"), Some(Role::Level(0)));
        assert_eq!(role("rusty_lantern_LOD3"), Some(Role::Level(3)));
        assert_eq!(role("chest_LOD12"), Some(Role::Level(12)));
        assert_eq!(role("chest_COL_00"), Some(Role::Collision(0)));
        assert_eq!(role("chest_COL_07"), Some(Role::Collision(7)));
        assert_eq!(role("chest_COL_113"), Some(Role::Collision(113)));
        assert_eq!(role("model_LOD1.001"), Some(Role::Level(1)));
        assert_eq!(role("model_COL_02.014"), Some(Role::Collision(2)));
    }

    #[test]
    fn other_names_are_ordinary_parts() {
        for name in [
            "",
            "chest",
            "LOD0",
            "_LOD0",
            "_COL_01",
            "chest_LOD",
            "chest_LODx",
            "chest_lod0",
            "chest_LOD0_old",
            "chest_COL",
            "chest_COL_",
            "chest_COL1",
            "chest_LOD-1",
            "chest_LOD99999999999999999999",
            "chest.001",
            "COLLAR_7",
            "größe_LÖD1",
            "宝箱",
        ] {
            assert_eq!(role(name), None, "{name:?}");
        }
        assert_eq!(role("宝箱_LOD2"), Some(Role::Level(2)));
    }
}
