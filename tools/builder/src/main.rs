//! A utility project for building and packaging Rune binaries.

mod error;

use std::env;
use std::env::consts::{self, EXE_SUFFIX};
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use regex::Regex;

use because::Context as _;

use crate::error::{Message, Result};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let mut it = env::args();
    it.next();

    let mut channel = None::<Box<str>>;

    while let Some(args) = it.next() {
        match args.as_str() {
            "--channel" => {
                let name = it.next().context(Message::ExpectedChannel)?;
                channel = Some(name.into_boxed_str())
            }
            other => {
                return Err(Message::UnsupportedOption(other.to_owned()).into());
            }
        }
    }

    let build = if let Some(channel) = channel {
        Build::Channel(channel)
    } else {
        let version = Version::github_ref_version()?;
        env::set_var("RUNE_VERSION", &version);
        Build::Version(version)
    };

    do_build(build)?;
    Ok(())
}

#[derive(Debug, Clone)]
#[allow(unused)]
struct Version {
    base: String,
    major: u32,
    minor: u32,
    patch: u32,
    pre: Option<u32>,
}

impl Version {
    /// Get the version from GITHUB_REF.
    fn github_ref_version() -> Result<Version> {
        let version = match env::var("GITHUB_REF") {
            Ok(version) => version,
            _ => return Err(Message::MissingGithubRef.into()),
        };

        let mut it = version.split('/');

        let version = match (it.next(), it.next(), it.next()) {
            (Some("refs"), Some("tags"), Some(version)) => {
                Version::open(version)?.context(Message::ExpectedValidVersion)?
            }
            _ => return Err(Message::ExpectedTagRef.into()),
        };

        Ok(version)
    }

    /// Open a version by matching it against the given string.
    pub fn open(version: impl AsRef<str>) -> Result<Option<Version>> {
        let version_re = Regex::new(r"^(\d+)\.(\d+)\.(\d+)(-.+\.(\d+))?$")
            .context(Message::CompilingVersionPattern)?;
        let version = version.as_ref();

        let m = match version_re.captures(version) {
            Some(m) => m,
            None => return Ok(None),
        };

        let parse = |s: &str| -> Result<u32> {
            s.parse()
                .with_context(|| Message::ParsingVersion(version.to_owned()))
        };

        let (Some(major), Some(minor), Some(patch)) = (m.get(1), m.get(2), m.get(3)) else {
            return Ok(None);
        };

        let major = parse(major.as_str())?;
        let minor = parse(minor.as_str())?;
        let patch = parse(patch.as_str())?;
        let pre = m.get(5).map(|s| parse(s.as_str())).transpose()?;

        Ok(Some(Self {
            base: version.to_string(),
            major,
            minor,
            patch,
            pre,
        }))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.base.fmt(fmt)
    }
}

impl AsRef<[u8]> for Version {
    fn as_ref(&self) -> &[u8] {
        self.base.as_bytes()
    }
}

impl AsRef<OsStr> for Version {
    fn as_ref(&self) -> &OsStr {
        self.base.as_ref()
    }
}

fn cargo<S>(args: impl AsRef<[S]>) -> Result<()>
where
    S: AsRef<str> + AsRef<OsStr>,
{
    println!(
        "cargo {}",
        args.as_ref()
            .iter()
            .map(|s| s.as_ref())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let status = Command::new("cargo")
        .args(args.as_ref())
        .status()
        .context(Message::RunningCargo)?;

    if !status.success() {
        return Err(Message::CargoFailed.into());
    }

    Ok(())
}

fn create_release_zip(
    dest: &Path,
    version: impl fmt::Display,
    sources: impl IntoIterator<Item: AsRef<Path>>,
) -> Result<()> {
    if !dest.is_dir() {
        fs::create_dir_all(dest).with_context(|| Message::CreatingDirectory(dest.to_owned()))?;
    }

    let zip_file = dest.join(format!(
        "rune-{version}-{os}-{arch}.zip",
        version = version,
        os = consts::OS,
        arch = consts::ARCH
    ));

    println!("Creating Zip File: {}", zip_file.display());
    create_zip(&zip_file, sources)?;
    Ok(())
}

fn create_zip(file: &Path, sources: impl IntoIterator<Item: AsRef<Path>>) -> Result<()> {
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    let out = fs::File::create(file).with_context(|| Message::CreatingFile(file.to_owned()))?;
    let mut zip = zip::ZipWriter::new(out);

    for p in sources {
        let p = p.as_ref();
        println!("{}: adding: {}", file.display(), p.display());

        let file_name = p
            .file_name()
            .and_then(OsStr::to_str)
            .context(Message::FileNameNotString)?;

        let adding = || Message::AddingToZip(p.to_owned());

        zip.start_file(file_name, options).with_context(adding)?;
        let mut from = fs::File::open(p).with_context(|| Message::OpeningFile(p.to_owned()))?;
        io::copy(&mut from, &mut zip).with_context(adding)?;
    }

    zip.finish()
        .with_context(|| Message::FinishingZip(file.to_owned()))?;
    Ok(())
}

fn create_gz(output: impl AsRef<Path>, input: impl AsRef<Path>) -> Result<()> {
    use flate2::write::GzEncoder;
    use flate2::Compression;

    let output = output.as_ref();
    let input = input.as_ref();

    println!("building: {}", output.display());

    let compressing = || Message::Compressing(input.to_owned());

    let source = fs::File::open(input).with_context(|| Message::OpeningFile(input.to_owned()))?;
    let dest =
        fs::File::create(output).with_context(|| Message::CreatingFile(output.to_owned()))?;

    let mut source = io::BufReader::new(source);
    let mut encoder = GzEncoder::new(dest, Compression::default());

    io::copy(&mut source, &mut encoder).with_context(compressing)?;
    encoder.finish().with_context(compressing)?;
    Ok(())
}

fn do_build(build: Build) -> Result<()> {
    let readme = PathBuf::from("README.md");
    let release_dir = PathBuf::from("target").join("release");
    let upload = Path::new("dist");

    if !upload.is_dir() {
        fs::create_dir_all(upload).context(Message::CreatingUploadDirectory)?;
    }

    let rune = release_dir.join(format!("rune{EXE_SUFFIX}"));
    let rune_languageserver = release_dir.join(format!("rune-languageserver{EXE_SUFFIX}"));

    if !rune.is_file() {
        println!("building: {}", rune.display());
        cargo(["build", "--release", "--bin", "rune"]).context(Message::BuildingRune)?;
    }

    if !rune_languageserver.is_file() {
        println!("building: {}", rune_languageserver.display());
        cargo(["build", "--release", "--bin", "rune-languageserver"])
            .context(Message::BuildingLanguageServer)?;
    }

    // Create a zip file containing everything related to rune.
    create_release_zip(upload, &build, vec![&readme, &rune, &rune_languageserver])
        .context(Message::BuildingZip)?;

    if build.is_channel() {
        // Create rune and rune-languageserver gzips.
        for (name, path) in [
            ("rune", &rune),
            ("rune-languageserver", &rune_languageserver),
        ] {
            create_gz(
                upload.join(format!(
                    "{name}-{os}-{arch}.gz",
                    os = consts::OS,
                    arch = consts::ARCH
                )),
                path,
            )
            .context(Message::BuildingGz(name))?;

            if consts::ARCH == "x86_64" {
                create_gz(
                    upload.join(format!("{name}-{os}.gz", os = consts::OS)),
                    path,
                )
                .context(Message::BuildingGz(name))?;
            }
        }
    }

    Ok(())
}

enum Build {
    Channel(Box<str>),
    Version(Version),
}

impl Build {
    /// Test if the build is a channel.
    fn is_channel(&self) -> bool {
        matches!(self, Self::Channel(..))
    }
}

impl fmt::Display for Build {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Channel(channel) => write!(f, "{channel}")?,
            Self::Version(version) => write!(f, "{version}")?,
        }

        Ok(())
    }
}
