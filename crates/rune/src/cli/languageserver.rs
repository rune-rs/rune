use because::Context as _;

use crate::cli::error::{Message, Result};
use crate::languageserver;
use crate::{Context, Options};

pub(super) async fn run(context: Context) -> Result<()> {
    let options = Options::from_default_env()?;

    let ls = languageserver::builder()
        .with_context(context)
        .with_options(options)
        .with_stdio()
        .build()
        .context(Message::BuildingLanguageServer)?;

    ls.run().await.context(Message::RunningLanguageServer)?;
    Ok(())
}
