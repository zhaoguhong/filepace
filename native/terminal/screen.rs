//! Keep the emulator's selection on the same grid used to draw the terminal.
//! gpui-terminal's ready-made view owns both the mutable grid and the first
//! keystroke interceptor, so it cannot conditionally give Ctrl+C to the shell.
use super::pty::LocalPty;
use alacritty_terminal::{
    event::{Event, EventListener},
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{Config, Osc52, Term, TermMode},
    vte::ansi::Processor,
};
use gpui_terminal::{DEFAULT_GRID_SIZE, ExitReport, GridSize, Result, Transport};
use std::sync::{Arc, Mutex, OnceLock};

pub struct Replies(async_channel::Sender<Vec<u8>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        // Only protocol replies go back to the program. In particular it
        // cannot access the system clipboard via an OSC 52 escape sequence.
        if let Event::PtyWrite(text) = event {
            let _ = self.0.try_send(text.into_bytes());
        }
    }
}

pub struct Grid {
    pub term: Term<Replies>,
    parser: Processor,
}

impl Grid {
    pub fn new(input: async_channel::Sender<Vec<u8>>) -> Self {
        let config = Config {
            osc52: Osc52::Disabled,
            ..Default::default()
        };
        Self {
            term: Term::new(config, &DEFAULT_GRID_SIZE, Replies(input)),
            parser: Processor::new(),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn size(&self) -> GridSize {
        GridSize {
            columns: self.term.columns(),
            rows: self.term.screen_lines(),
        }
    }

    pub fn point(&self, column: usize, row: usize) -> Point {
        Point::new(
            Line(row as i32 - self.term.grid().display_offset() as i32),
            Column(column),
        )
    }

    pub fn mouse_reporting(&self) -> bool {
        self.term.mode().contains(TermMode::SGR_MOUSE)
            && self.term.mode().intersects(TermMode::MOUSE_MODE)
    }

    #[cfg(any(all(test, unix), feature = "ui-smoke"))]
    pub fn row_text(&self, row: usize) -> String {
        self.term
            .bounds_to_string(self.point(0, row), self.point(self.term.columns() - 1, row))
    }
}

#[derive(Clone)]
pub(super) struct Screen {
    grid: Arc<Mutex<Grid>>,
    exit: Arc<OnceLock<ExitReport>>,
    changed: async_channel::Sender<()>,
}

impl Screen {
    fn new(input: async_channel::Sender<Vec<u8>>) -> (Self, async_channel::Receiver<()>) {
        let (changed, receiver) = async_channel::bounded(1);
        (
            Self {
                grid: Arc::new(Mutex::new(Grid::new(input))),
                exit: Arc::default(),
                changed,
            },
            receiver,
        )
    }

    pub(super) fn output(&self, bytes: &[u8]) {
        self.grid.lock().unwrap().feed(bytes);
        let _ = self.changed.try_send(());
    }

    pub(super) fn exited(&self, report: ExitReport) {
        let _ = self.exit.set(report);
        let _ = self.changed.try_send(());
    }
}

#[derive(Clone)]
pub struct Session {
    pty: Arc<Mutex<LocalPty>>,
    screen: Screen,
    pub changed: async_channel::Receiver<()>,
}

impl Session {
    pub(super) fn start(
        command: portable_pty::CommandBuilder,
        startup: Option<tempfile::TempDir>,
    ) -> Result<Self> {
        let (input, queue) = async_channel::bounded(256);
        let (screen, changed) = Screen::new(input.clone());
        let pty = LocalPty::spawn(command, screen.clone(), startup, input, queue)?;
        Ok(Self {
            pty: Arc::new(Mutex::new(pty)),
            screen,
            changed,
        })
    }

    #[cfg(test)]
    pub fn fixture() -> (Self, async_channel::Receiver<Vec<u8>>) {
        let (input, queue) = async_channel::bounded(256);
        let (screen, changed) = Screen::new(input.clone());
        (
            Self {
                pty: Arc::new(Mutex::new(LocalPty::fixture(input))),
                screen,
                changed,
            },
            queue,
        )
    }

    pub fn with_grid<R>(&self, f: impl FnOnce(&mut Grid) -> R) -> R {
        f(&mut self.screen.grid.lock().unwrap())
    }

    pub fn exit_report(&self) -> Option<ExitReport> {
        self.screen.exit.get().copied()
    }

    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        self.pty.lock().unwrap().write(bytes)
    }

    pub fn resize(&self, size: GridSize) -> Result<()> {
        self.with_grid(|grid| grid.term.resize(size));
        self.pty.lock().unwrap().resize(size)
    }

    #[cfg(feature = "ui-smoke")]
    pub fn size(&self) -> GridSize {
        self.with_grid(|grid| grid.size())
    }

    #[cfg(any(all(test, unix), feature = "ui-smoke"))]
    pub fn process_id(&self) -> Option<u32> {
        self.pty.lock().unwrap().process_id()
    }

    #[cfg(all(test, unix))]
    pub fn terminate(&self) -> Result<()> {
        self.pty.lock().unwrap().terminate()
    }
}
