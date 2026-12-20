// SPDX-License-Identifier: MPL-2.0
mod compose;
mod demo;
mod history;
mod ui;

use crossterm::{
    cursor::Show,
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind,
        KeyModifiers,
    },
    execute,
    terminal::*,
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    env,
    io::{self, IsTerminal, stdout},
    path::PathBuf,
    time::Duration,
};
use tokio::signal::unix::{SignalKind, signal};
use tuxt_client::{Client, Error};
use tuxt_theme::Theme;

struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(stdout(), DisableBracketedPaste, LeaveAlternateScreen, Show);
        let _ = disable_raw_mode();
    }
}

enum Work {
    Load(history::Request),
    Watch(tuxt_client::Cursor),
    Reconnect,
    Stopped,
}

async fn connect(demo: bool) -> Result<Client, Error> {
    if demo {
        history::demo().await
    } else {
        Client::connect(tuxt_client::default_socket()?).await
    }
}

async fn watch(mut client: Client, cursor: tuxt_client::Cursor) -> Result<(), Error> {
    client.call(cursor.watch()).await?;
    Ok(())
}

impl Work {
    async fn run(&self, demo: bool) -> Result<Option<history::View>, Error> {
        match self {
            Self::Load(request) => tokio::time::timeout(Duration::from_secs(8), async {
                let mut client = connect(demo).await?;
                history::load(&mut client, request).await.map(Some)
            })
            .await
            .map_err(|_| Error::Unavailable)?,
            Self::Watch(cursor) => {
                tokio::time::timeout(Duration::from_secs(12), async {
                    watch(connect(demo).await?, *cursor).await
                })
                .await
                .map_err(|_| Error::Unavailable)??;
                Ok(None)
            }
            Self::Reconnect => {
                tokio::time::sleep(Duration::from_secs(2)).await;
                Ok(None)
            }
            Self::Stopped => std::future::pending().await,
        }
    }

    fn next(&self, app: &mut ui::App, result: Result<Option<history::View>, Error>) -> Self {
        match result {
            Ok(Some(view)) => {
                app.update(Ok(view));
                app.cursor().map_or(Self::Reconnect, Self::Watch)
            }
            // A null idle reply also rechecks lock and connection state.
            Ok(None) => Self::Load(app.request()),
            Err(error) => {
                app.update(Err(error));
                match error {
                    Error::Expired if matches!(self, Self::Watch(_)) => Self::Load(app.request()),
                    Error::Expired | Error::Io | Error::Unavailable | Error::Busy => {
                        Self::Reconnect
                    }
                    _ => Self::Stopped,
                }
            }
        }
    }
}

async fn run(demo: bool) -> io::Result<()> {
    if !io::stdin().is_terminal() || !stdout().is_terminal() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut quit = signal(SignalKind::quit())?;
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hangup = signal(SignalKind::hangup())?;
    let mut theme = Theme::resolve(
        &env::var("TUXT_THEME").unwrap_or_else(|_| "auto".into()),
        &PathBuf::from(env::var_os("HOME").unwrap_or_default()),
    );
    let rgb = matches!(env::var("COLORTERM").as_deref(), Ok("truecolor" | "24bit"));
    enable_raw_mode()?;
    let _restore = Restore;
    execute!(stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;
    let vim = env::var("TUXT_VIM").as_deref() == Ok("1");
    let mut app = ui::App::default();
    let mut editor = compose::Editor::default();
    let mut tick = tokio::time::interval(Duration::from_millis(40));
    let mut palette_tick = tokio::time::interval(Duration::from_secs(1));
    let mut work = Work::Load(app.request());
    loop {
        // Dropping the pending future closes its socket. An obsolete page
        // or long poll cannot publish after navigation starts a new request.
        let next = {
            let pending = work.run(demo);
            tokio::pin!(pending);
            let mut dirty = true;
            loop {
                if dirty {
                    let palette = if rgb { theme.palette } else { None };
                    terminal.draw(|f| {
                        if !editor.draw(f, palette) {
                            app.draw(f, palette);
                        }
                    })?;
                    dirty = false;
                }
                tokio::select! {
                    _ = quit.recv() => return Ok(()),
                    _ = term.recv() => return Ok(()),
                    _ = interrupt.recv() => return Ok(()),
                    _ = hangup.recv() => return Ok(()),
                    result = &mut pending => {
                        let next=work.next(&mut app,result);
                        editor.sync(&app.request(),app.cursor().is_some());
                        break next
                    }
                    revoked = editor.complete() => {
                        if let Some(error)=revoked {
                            let next=work.next(&mut app,Err(error));
                            editor.sync(&app.request(),false);
                            break next
                        }
                        dirty=true;
                    }
                    _ = palette_tick.tick() => dirty |= theme.refresh(),
                    _ = tick.tick() => {
                        if !event::poll(Duration::ZERO)? {continue}
                        match event::read()? {
                            Event::Resize(..) => dirty=true,
                            Event::Paste(text)=>{
                                if !editor.paste(&text){app.paste(&text);}
                                dirty=true;
                            }
                            Event::Key(k) if k.kind!=KeyEventKind::Release => {
                                if k.code==KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL){return Ok(())}
                                if app.cursor().is_some() && !app.modal() && (editor.active() || k.code==KeyCode::F(8)) && editor.key(k,&app.request(),demo){
                                    dirty=true;
                                    continue
                                }
                                let key=if app.modal(){
                                    k.code
                                }else{
                                    match k.code {
                                        KeyCode::Char('f') if k.modifiers.contains(KeyModifiers::CONTROL)=>KeyCode::Char('/'),
                                        KeyCode::Char('q') => return Ok(()),
                                        KeyCode::Char('r') => break Work::Load(app.request()),
                                        KeyCode::Char('h') if vim=>KeyCode::Left,
                                        KeyCode::Char('j') if vim=>KeyCode::Down,
                                        KeyCode::Char('k') if vim=>KeyCode::Up,
                                        KeyCode::Char('l') if vim=>KeyCode::Right,
                                        key=>key,
                                    }
                                };
                                if let Some(request)=app.key(key){break Work::Load(request)}
                                dirty=true;
                            }
                            _ => ()
                        }
                    }
                }
            }
        };
        work = next;
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let demo = match args.as_slice() {
        [] => false,
        [arg] if arg == "--demo" => true,
        _ => {
            eprintln!("Usage: tuxt-tui [--demo]");
            return std::process::ExitCode::FAILURE;
        }
    };
    std::panic::set_hook(Box::new(|_| {}));
    if run(demo).await.is_err() {
        eprintln!("Tuxt requires an interactive terminal.");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod sync_tests;
