use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::str::Utf8Error;

use because::Context;

#[derive(because::Error)]
struct Error {
    message: Message,
    source: Option<Source>,
}

#[derive(because::Message)]
enum Message {
    #[message("missing OUT_DIR")]
    MissingOutDir,
    #[message("running git")]
    RunningGit,
    #[message("decoding the output of git")]
    DecodingGit,
    #[message("writing version.txt")]
    WritingVersion,
}

#[derive(Debug, because::Source)]
enum Source {
    Io(io::Error),
    Utf8(Utf8Error),
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Error> {
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").context(Message::MissingOutDir)?);

    let version = if let Ok(rune_version) = env::var("RUNE_VERSION") {
        rune_version
    } else {
        let output = Command::new("git")
            .args(["rev-parse", "--short", "HEAD"])
            .output()
            .context(Message::RunningGit)?;

        let rev = std::str::from_utf8(&output.stdout)
            .context(Message::DecodingGit)?
            .trim();

        format!("git-{rev}")
    };

    fs::write(out_dir.join("version.txt"), version).context(Message::WritingVersion)?;
    Ok(())
}
