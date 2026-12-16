mod autocomplete;
pub(crate) use self::autocomplete::build as build_autocomplete;

use because::Context;

use crate::alloc::borrow::Cow;
use crate::doc::{Artifacts, Message, Result};

mod embed {
    use rust_embed::RustEmbed;

    #[derive(RustEmbed)]
    #[folder = "src/ace/static"]
    pub(super) struct Assets;
}

pub(crate) fn theme(artifacts: &mut Artifacts) -> Result<()> {
    for name in ["rune-mode.js", "rune-highlight-rules.js"] {
        artifacts.asset(false, name, || {
            let file = embed::Assets::get(name).context(Message::Missing(name))?;
            Ok(Cow::try_from(file.data)?)
        })?;
    }

    Ok(())
}
