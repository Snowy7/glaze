//! Writing in a RichEdit: Markdown and code look like what they mean while they are typed, and
//! lists go on by themselves. Only plain text goes in and comes out. Notes writes in a window of
//! its own, the note on the desktop in a field its widget draws; both are a [`Page`].
pub mod code;
mod dress;
mod page;
pub mod style;

pub use dress::{Dress, Dresser, Inks, Wear, color, foreign};
pub use page::Page;
