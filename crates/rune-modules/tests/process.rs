#![cfg(all(feature = "process", not(miri)))]

use rune::alloc;
use rune::runtime::Bytes;
use rune::sync::Arc;
use rune::{Context, Source, Sources, Vm};

/// Both methods are resolved when the script runs, so without running one a
/// method which was never registered goes unnoticed.
#[tokio::test]
async fn a_script_can_wait_for_the_status_and_output_of_a_command() -> rune::support::Result<()> {
    let mut context = Context::with_default_modules()?;
    context.install(rune_modules::process::module(true)?)?;

    let mut sources = Sources::new();
    sources.insert(Source::memory(
        r#"
        use process::{Command, Stdio};

        pub async fn main(program) {
            let command = Command::new(program);
            command.arg("--version");
            // Keeps `status` quiet, while `output` captures stdout regardless.
            command.stdout(Stdio::null());

            let status = command.status().await?;
            let output = command.output().await?;
            Ok((status.success(), output.status.success(), output.stdout))
        }
        "#,
    )?)?;

    let unit = rune::prepare(&mut sources).with_context(&context).build()?;
    let runtime = Arc::try_new(context.runtime()?)?;
    let vm = Vm::new(runtime, Arc::try_new(unit)?);

    let program = alloc::String::try_from(env!("CARGO"))?;
    let value = vm.send_execute(["main"], (program,))?.complete().await?;
    let result: Result<(bool, bool, Bytes), rune::support::Error> = rune::from_value(value)?;
    let (status, output_status, stdout) = result?;

    assert!(status);
    assert!(output_status);
    assert!(
        stdout.starts_with(b"cargo"),
        "{:?}",
        std::str::from_utf8(&stdout)
    );
    Ok(())
}
