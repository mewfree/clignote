pub mod app;
mod completion;
pub mod config;
pub mod fold;
pub mod git;
pub mod journal;
pub mod keymap;
pub mod layout;
mod links;
pub mod pane;
pub mod picker;
pub mod structure;
pub mod ui;
pub mod wrap;

pub use app::App;

use std::io;
use std::time::{Duration, Instant};

use crossterm::{
    cursor::{SetCursorStyle, Show},
    event::{self, DisableMouseCapture, EnableMouseCapture, Event},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};

type Term = Terminal<CrosstermBackend<io::Stdout>>;

pub fn run(file_path: Option<&str>) -> anyhow::Result<()> {
    let mut app = App::new(file_path)?;

    // Leave the shell usable, and the panic message readable, after a crash.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = restore_terminal();
        default_hook(info);
    }));

    let result = setup_terminal().and_then(|mut terminal| event_loop(&mut terminal, &mut app));
    let restored = restore_terminal();
    result.and(restored)
}

fn event_loop(terminal: &mut Term, app: &mut App) -> anyhow::Result<()> {
    while !app.should_quit {
        terminal.draw(|f| ui::render(f, app))?;
        // Thin bar in Insert mode; otherwise the user's own cursor shape.
        let style = match app.mode {
            app::Mode::Insert => SetCursorStyle::SteadyBar,
            _ => SetCursorStyle::DefaultUserShape,
        };
        execute!(terminal.backend_mut(), style)?;

        // Block until something happens: redrawing on an idle poll would only
        // burn CPU. The only timers are the commit spinner and the which-key
        // delay.
        if app.commit_job.is_some() {
            let idle = !event::poll(Duration::from_millis(100))?;
            if app.poll_commit_job() || idle {
                continue;
            }
        }
        if let Some(due) = app.hint_due {
            let wait = due.saturating_duration_since(Instant::now());
            if !event::poll(wait)? {
                app.show_pending_hint();
                continue;
            }
        }
        // Handle everything already queued (a paste, key repeat) before
        // drawing again.
        loop {
            match event::read()? {
                Event::Key(key) => app.handle_key(key),
                Event::Mouse(mouse) => app.handle_mouse(mouse),
                _ => {}
            }
            if app.should_quit || !event::poll(Duration::ZERO)? {
                break;
            }
        }
    }
    Ok(())
}

fn setup_terminal() -> anyhow::Result<Term> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    Ok(Terminal::new(CrosstermBackend::new(stdout))?)
}

fn restore_terminal() -> anyhow::Result<()> {
    disable_raw_mode()?;
    execute!(
        io::stdout(),
        SetCursorStyle::DefaultUserShape,
        DisableMouseCapture,
        LeaveAlternateScreen,
        Show
    )?;
    Ok(())
}
