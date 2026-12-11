mod screen;
mod view;

use crossterm::{
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind,
    },
    execute,
};
use gennie_db::Database;
use gennie_plugin_lab::{Browser, Codex, Lab, Result};
use std::{
    env, fs,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::Duration,
};

const USAGE: &str = "Uso: cargo run --locked -p gennie-plugin-lab-tui -- [--data-dir DIRECTORIO] [--codex-model MODELO] [--browser-runtime DIRECTORIO] [--browser-profile DIRECTORIO]";

fn main() {
    if let Err(error) = launch() {
        eprintln!("Banco de plugins: {error}");
        std::process::exit(1);
    }
}

fn launch() -> Result<()> {
    let mut arguments = env::args_os().skip(1).peekable();
    if arguments.peek().is_some_and(|flag| flag == "--mcp") {
        arguments.next();
        let socket = arguments.next().ok_or("Falta el socket MCP del banco")?;
        if arguments.next().is_some() {
            return Err("Argumentos sobrantes para MCP del banco".into());
        }
        return gennie_mcp::bridge(Path::new(&socket));
    }
    let mut directory = None;
    let mut browser_runtime = None;
    let mut shared_profile = None;
    let mut model = Codex::DEFAULT_MODEL.to_owned();
    while let Some(flag) = arguments.next() {
        if flag == "--help" || flag == "-h" {
            println!("{USAGE}");
            return Ok(());
        }
        if flag == "--data-dir" {
            directory = Some(PathBuf::from(
                arguments
                    .next()
                    .filter(|path| !path.is_empty())
                    .ok_or("Indica un directorio después de --data-dir")?,
            ));
        } else if flag == "--browser-runtime" {
            browser_runtime = Some(PathBuf::from(
                arguments
                    .next()
                    .filter(|path| !path.is_empty())
                    .ok_or("Indica un directorio después de --browser-runtime")?,
            ));
        } else if flag == "--browser-profile" {
            shared_profile = Some(PathBuf::from(
                arguments
                    .next()
                    .filter(|path| !path.is_empty())
                    .ok_or("Indica un directorio después de --browser-profile")?,
            ));
        } else if flag == "--codex-model" {
            model = arguments
                .next()
                .and_then(|value| value.into_string().ok())
                .ok_or("Indica un modelo después de --codex-model")?;
        } else {
            return Err(USAGE.into());
        }
    }
    let directory = match directory {
        Some(directory) => directory,
        None => default_directory()?,
    };
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("Abre el banco de plugins en una terminal interactiva".into());
    }

    let database = open_database(&directory)?;
    let lab = Lab::new(database.clone())?;
    let gennie_browser = default_directory()?.with_file_name("browser");
    let runtime = std::path::absolute(browser_runtime.unwrap_or_else(|| gennie_browser.clone()))?;
    let profile =
        std::path::absolute(shared_profile.unwrap_or_else(|| gennie_browser.join("profile")))?;
    let browser = Browser::new(
        directory.canonicalize()?.join("browser"),
        profile,
        runtime,
        database.clone(),
    )?;
    let codex = Codex::new(model, browser.clone())?;
    let app_result = run(&lab, &codex);
    let browser_result = browser.close();
    let close_result = database.close();
    app_result.and(browser_result).and(close_result)
}

fn default_directory() -> Result<PathBuf> {
    if cfg!(target_os = "macos") {
        let home = env::var_os("HOME").ok_or("No se encontró el directorio de usuario")?;
        return Ok(PathBuf::from(home).join("Library/Application Support/Gennie/plugin-lab"));
    }
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .ok_or("No se encontró el directorio de datos de usuario")?;
    Ok(data.join("gennie/plugin-lab"))
}

fn open_database(directory: &Path) -> Result<Database> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(directory)?;
    let path = directory.join("plugin-lab.sqlite3");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(&path)?;
    Database::open(&path, 500)
}

fn run(lab: &Lab, codex: &Codex) -> Result<()> {
    let mut screen = screen::Screen::tasks(lab, None)?;
    let mut terminal = match ratatui::try_init() {
        Ok(terminal) => terminal,
        Err(error) => {
            ratatui::restore();
            return Err(error.into());
        }
    };
    let mut browser_job: Option<JoinHandle<Result<()>>> = None;
    let result = (|| -> Result<()> {
        execute!(io::stdout(), EnableBracketedPaste, EnableMouseCapture)?;
        let mut message = String::new();
        loop {
            if browser_job.as_ref().is_some_and(JoinHandle::is_finished)
                && let Some(job) = browser_job.take()
            {
                message = match job.join() {
                    Ok(Ok(())) => {
                        "Navegador del banco abierto. Inicia sesión allí si hace falta.".into()
                    }
                    Ok(Err(error)) => error.to_string(),
                    Err(_) => "El navegador del banco terminó inesperadamente".into(),
                };
            }
            match screen.finish(lab, codex) {
                Ok(Some(next)) => screen = next,
                Ok(None) => {}
                Err(error) => {
                    screen = screen::Screen::tasks(lab, None)?;
                    message = error.to_string();
                }
            }
            terminal.draw(|frame| view::draw(frame, &mut screen, &message, codex.model()))?;
            if (screen.is_working() || browser_job.is_some())
                && !event::poll(Duration::from_millis(100))?
            {
                continue;
            }
            let input = match event::read()? {
                Event::Mouse(mouse)
                    if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                        && screen.can_run_all()
                        && view::run_all_button(terminal.size()?.into())
                            .contains((mouse.column, mouse.row).into()) =>
                {
                    Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE))
                }
                Event::Mouse(mouse)
                    if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                        && screen.can_run_all()
                        && view::ca2web_button(terminal.size()?.into())
                            .contains((mouse.column, mouse.row).into()) =>
                {
                    Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE))
                }
                Event::Mouse(mouse)
                    if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                        && screen.can_test_all()
                        && view::test_all_button(terminal.size()?.into())
                            .contains((mouse.column, mouse.row).into()) =>
                {
                    Event::Key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE))
                }
                input => input,
            };
            if let Event::Key(key) = input {
                if key.is_release() {
                    continue;
                }
                if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
                    || key.code == KeyCode::Char('q') && screen.is_home()
                {
                    break;
                }
                if browser_job.is_some()
                    && screen.can_open_browser()
                    && matches!(
                        key.code,
                        KeyCode::Char('n' | 'r' | 'R' | 'j' | 'c' | 's' | 't')
                    )
                {
                    continue;
                }
            }
            let opens_browser = match input {
                Event::Key(key) => key.code == KeyCode::Char('b'),
                Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
                    view::browser_button(terminal.size()?.into())
                        .contains((mouse.column, mouse.row).into())
                }
                _ => false,
            };
            if opens_browser && screen.can_open_browser() {
                if browser_job.is_none() {
                    let browser = codex.browser().clone();
                    browser_job = Some(
                        thread::Builder::new()
                            .name("plugin-lab-browser".into())
                            .spawn(move || browser.open())?,
                    );
                    message = "Abriendo Gennie Web…".into();
                }
                continue;
            }
            match screen.input(lab, codex, input) {
                Ok(Some(next)) => {
                    screen = next;
                    message.clear();
                }
                Ok(None) => {}
                Err(error) => message = error.to_string(),
            }
        }
        Ok(())
    })();
    let paste_result = execute!(io::stdout(), DisableBracketedPaste, DisableMouseCapture);
    let restore_result = ratatui::try_restore();
    drop(screen);
    let browser_job_result = browser_job.map_or(Ok(()), |job| {
        job.join()
            .map_err(|_| "El navegador del banco terminó inesperadamente")?
    });
    result
        .and(browser_job_result)
        .and(paste_result.map_err(Into::into))
        .and(restore_result.map_err(Into::into))
}
