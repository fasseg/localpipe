//! Step 2: the object without its background.

use iced::Element;
use iced::widget::column;
use lucide_icons::Icon;

use super::{Edit, edit};
use crate::state::studio::{Look, Step};
use crate::state::{Message, State};
use crate::theme::{color, space};
use crate::widgets::{Kind, action, note, soft};

pub fn view(state: &State) -> Element<'_, Message> {
    let studio = &state.studio;
    let working = state.studio_working(Step::CutOut).is_some();
    let look = studio.cut_out.as_ref().map(|cut_out| cut_out.look);
    let text = |symbol, color, text: &'static str| Some(note(symbol, color, text));
    let verdict = match look {
        _ if working => None,
        Some(Look::Known(seen)) if seen.empty => text(
            Icon::CircleAlert,
            color::DANGER,
            "Nothing is left. The object could not be told from its background. Choose a picture \
             with a plain background in another colour.",
        ),
        Some(Look::Known(seen)) if seen.cut_off => text(
            Icon::TriangleAlert,
            color::TEXT,
            "The object touches the edge of the picture. The model will be cut off flat there. \
             If that is not what you want, choose a picture that shows all of it.",
        ),
        Some(Look::Known(_)) => {
            text(Icon::Check, color::ACCENT, "The whole object is visible. This is a good start.")
        }
        Some(Look::Missing) => text(
            Icon::CircleAlert,
            color::DANGER,
            "The file of the cut-out is missing. Finished models stay, but no other version can \
             be made from it.",
        ),
        Some(Look::Pending) | None => None,
    };
    let already = studio.cut_out.is_some() && studio.cut_out == studio.picture;
    let about = if already {
        "This picture has a transparent background already, so it is used as it is."
    } else if studio.cut_out.is_none() {
        "Only the object itself should become a 3D model, so everything around it is removed first."
    } else {
        "Only what is left on the checkerboard becomes part of the model. Check that nothing is \
         missing and nothing of the background is left."
    };
    let other = edit(Edit::Show(Step::Picture));
    let other = action(Kind::Secondary, "Choose another picture", Some(other));
    column![soft(about), verdict, other.icon(Icon::Image).wide()].spacing(space::L).into()
}
