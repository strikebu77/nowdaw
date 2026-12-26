#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]
#[cfg(target_arch = "wasm32")]
fn main() {}
#[cfg(not(target_arch = "wasm32"))]
fn main() {
    if let Err(e) = run() {
        eprintln!("NowDAW: {e:#}");
        std::process::exit(1);
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn run() -> anyhow::Result<()> {
    use anyhow::{Context, bail, ensure};
    use nowdaw::{
        agent::{self, Access, Agent},
        storage,
    };
    use nowdaw_engine::{
        Project, Session,
        dsp::{Bounce, Graph},
        starter,
    };
    use std::{env, path::PathBuf};
    let mut args = env::args().skip(1).peekable();
    let command = match args.peek().map(String::as_str) {
        Some("agent" | "render" | "schema" | "--version" | "--help" | "-h") => args.next().unwrap(),
        _ => "studio".into(),
    };
    match command.as_str() {
        "--help" | "-h" => {
            println!(
                "NowDAW {}
  nowdaw [PROJECT.now] [--empty | --demo] [--stdio] [--dir DIR]
  nowdaw agent [PROJECT.now] [--demo] [--dir DIR]
  nowdaw render PROJECT.now OUTPUT.wav
  nowdaw schema

The desktop opens the editable starter when no project is given.
Agent mode uses local JSON-RPC or MCP over stdio and starts empty by default.
Export never replaces an existing file without an explicit overwrite flag.",
                env!("CARGO_PKG_VERSION")
            );
            return Ok(());
        }
        "--version" => {
            println!("NowDAW {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        "schema" => {
            println!("{}", serde_json::to_string_pretty(&agent::tools(true))?);
            return Ok(());
        }
        "render" => {
            let src = args.next().context("expected a .now project")?;
            let dst = args.next().context("expected a .wav destination")?;
            ensure!(
                args.next().is_none() && dst.to_lowercase().ends_with(".wav"),
                "expected a .wav destination"
            );
            let project = storage::load(src.as_ref())?;
            let options = Bounce::default();
            let mut graph = Graph::new(&project, options.rate)?;
            storage::bounce(dst.as_ref(), &mut graph, options, 0., false, |_| true)?;
            println!("Wrote {dst}");
            return Ok(());
        }
        _ => (),
    }
    let mut file = None;
    let mut demo = command == "studio";
    let mut stdio = command == "agent";
    let mut dir = env::current_dir()?;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => dir = PathBuf::from(args.next().context("missing workspace directory")?),
            "--empty" => demo = false,
            "--demo" => demo = true,
            "--stdio" => stdio = true,
            _ if !arg.starts_with('-') && file.is_none() => file = Some(PathBuf::from(arg)),
            _ => bail!("unexpected argument {arg}, see --help"),
        }
    }
    let project = if let Some(path) = &file {
        storage::load(path)?
    } else if demo {
        starter()
    } else {
        Project::default()
    };
    let mut session = Session::new(project)?;
    let agent = if stdio { Some(Agent::new(dir)?) } else { None };
    if command == "agent" {
        let mut rpc = agent.context("missing stdio workspace")?;
        return agent::serve(|v| rpc.respond(v, Access::headless(&mut session)));
    }
    nowdaw::desktop(session, file, agent)
}
