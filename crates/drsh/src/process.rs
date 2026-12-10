use dream_kernel::abi::{AppState, Surface, SurfaceView};

use crate::app::{AppKind, Handler, Loaded, app_error};
use crate::commands::{Args, fs_error};
use crate::error::{Error, Span, name};
use crate::eval::{Eval, shown};
use crate::parser::Expr;
use crate::surface::{self, Checked, Refused};
use crate::value::Value;
use crate::{AppError, AppSource, FsError};

const BAD_TRANSITION: &str = "drsh::app::bad_transition";
const BAD_STATE: &str = "drsh::app::bad_state";
pub(crate) const NOT_RUNNING: &str = "drsh::app::not_running";
const RUNNING: &str = "drsh::app::running";
const NOT_AN_APP: &str = "drsh::app::not_a_process";

const TRANSITION_HELP: &str = "return a transition from init() and update(state, msg): { state: <the new state>, effects: [] }";

fn bad_transition(app: &str, handler: Handler, what: &str, at: Span) -> Error {
    Error::new(
        BAD_TRANSITION,
        format!(
            "the {}() of the app `{app}` {what}; it must return a transition, {{ state, effects: [] }}",
            handler.name()
        ),
    )
    .label("not a transition")
    .help(TRANSITION_HELP)
    .at(at)
}

fn new_state(value: Value, app: &str, handler: Handler, at: Span) -> Result<Value, Error> {
    let Value::Record(fields) = value else {
        let what = format!("returned {}", value.type_name());
        return Err(bad_transition(app, handler, &what, at));
    };
    let mut state = None;
    for (field, value) in fields {
        match field.as_str() {
            "state" => state = Some(value),
            "effects" => match value {
                Value::Nothing => {}
                Value::List(effects) if effects.is_empty() => {}
                _ => {
                    return Err(bad_transition(
                        app,
                        handler,
                        "returned effects, and Dream has no effect an app may ask for",
                        at,
                    ));
                }
            },
            other => {
                let what = format!(
                    "returned the field `{}`; a transition has only `state` and `effects`",
                    shown(other)
                );
                return Err(bad_transition(app, handler, &what, at));
            }
        }
    }
    state.ok_or_else(|| bad_transition(app, handler, "returned no `state`", at))
}

fn not_running(app: &str, at: Span) -> Error {
    Error::new(NOT_RUNNING, format!("the app `{app}` is not running"))
        .label("not running")
        .help(format!("start it with `run {app}`"))
        .at(at)
}

const SURFACE_HELP: &str = "a surface/1 node is a text, button, input, list, table, row, column or panel; docs/repo/surfaces.md has their props";

fn refused(r: Refused, at: Option<Span>) -> Error {
    let error = Error::new(r.name, r.message)
        .label("not a surface/1 tree")
        .help(SURFACE_HELP);
    match at {
        Some(at) => error.at(at),
        None => error,
    }
}

pub(crate) enum Viewed {
    Text(String),
    Tree,
}

impl Eval<'_> {
    pub(crate) fn open_surface(&mut self, value: &Value) -> Result<String, Error> {
        let checked = if self.data_surface.as_ref() == Some(value) {
            surface::check_data(value)
        } else {
            surface::check(value)
        }
        .map_err(|r| refused(r, None))?;
        let title = checked.title.unwrap_or_else(|| "surface".to_owned());
        let note = format!("opened `{title}` in the pane beside the terminal");
        self.surfaces.push(Surface {
            app: None,
            title,
            view: SurfaceView::Tree(checked.tree),
        });
        Ok(note)
    }

    fn show_app(&mut self, app: &str, view: SurfaceView) {
        self.surfaces.push(Surface {
            app: Some(app.to_owned()),
            title: app.to_owned(),
            view,
        });
    }

    pub(crate) fn view_app(
        &mut self,
        loaded: &dyn Loaded,
        source: &AppSource,
        state: &Value,
        loaded_ms: u64,
        at: Span,
    ) -> Result<Option<Viewed>, Error> {
        if loaded.info().kind != (AppKind::Process { view: true }) {
            return Ok(None);
        }
        let app = source.name.clone();
        let value = self.invoke(
            loaded,
            source,
            Handler::View,
            state,
            &Value::Nothing,
            loaded_ms,
            at,
        )?;
        self.charge_copy(&value)?;
        let (viewed, checked): (Viewed, Result<Checked, Refused>) = match &value {
            Value::String(text) => (Viewed::Text(text.clone()), surface::text_view(text)),
            other if surface::claims(other) => (Viewed::Tree, surface::check(other)),
            other => {
                return Err(Error::new(
                    surface::name::NOT_A_SURFACE,
                    format!(
                        "the view() of the app `{app}` returned {}; a view returns a surface/1 tree, {{ surface: \"surface/1\", root }}, or a string",
                        other.type_name()
                    ),
                )
                .label("not a surface")
                .help(SURFACE_HELP)
                .at(at));
            }
        };
        let checked = checked.map_err(|r| {
            let message = format!(
                "the view() of the app `{app}` gave a tree that is refused: {}",
                r.message
            );
            refused(
                Refused {
                    name: r.name,
                    message,
                },
                Some(at),
            )
        })?;
        self.show_app(&app, SurfaceView::Tree(checked.tree));
        Ok(Some(viewed))
    }

    pub(crate) fn show_running(&mut self, at: Span) {
        for running in self.host.app_running() {
            let app = running.name;
            let shown = self.app_record(&app, at).and_then(|record| {
                let Some(record) = record.filter(|r| r.running) else {
                    return Ok(());
                };
                let (source, loaded, loaded_ms) = self.load_process(&app, at)?;
                let state = self.saved_state(&app, &record, at)?;
                self.view_app(&*loaded, &source, &state, loaded_ms, at)?;
                Ok(())
            });
            if let Err(e) = shown {
                self.show_app(
                    &app,
                    SurfaceView::Failed {
                        name: e.name().to_owned(),
                        message: e.message().to_owned(),
                    },
                );
            }
        }
    }

    fn app_arg(&mut self, expr: &Expr) -> Result<String, Error> {
        self.text_arg(expr, "an app's name")
    }

    fn app_record(&mut self, app: &str, at: Span) -> Result<Option<AppState>, Error> {
        self.charge(1)?;
        self.host.app_state(app).map_err(|why| {
            Error::new(
                BAD_STATE,
                format!("the state of the app `{app}` cannot be read: {why}"),
            )
            .label("no state")
            .at(at)
        })
    }

    fn saved_state(&mut self, app: &str, record: &AppState, at: Span) -> Result<Value, Error> {
        let state = Value::from_json(&record.state).map_err(|why| {
            Error::new(
                BAD_STATE,
                format!("the saved state of the app `{app}` is not a drsh value: {why}"),
            )
            .label("bad state")
            .at(at)
        })?;
        self.charge_copy(&state)?;
        Ok(state)
    }

    fn save_record(&mut self, app: &str, record: &AppState, at: Span) -> Result<(), Error> {
        self.charge_bytes(record.state.to_string().len() as u64)?;
        self.host.app_save(app, record).map_err(|e| match e {
            FsError::FileTooBig(_) | FsError::Full(_) => Error::new(
                BAD_STATE,
                format!(
                    "the new state of the app `{app}` is too big to save: {}",
                    fs_error(e, &dream_kernel::session::state_of(app)).message()
                ),
            )
            .label("too big a state")
            .help("keep less in the state")
            .at(at),
            e => fs_error(e, &dream_kernel::session::state_of(app)).at(at),
        })
    }

    fn load_process(
        &mut self,
        app: &str,
        at: Span,
    ) -> Result<(AppSource, Box<dyn Loaded>, u64), Error> {
        let source = self.load_source(app, at)?;
        if self.interrupted {
            return Err(app_error(AppError::Interrupted, &source, at, false));
        }
        let started = self.host.monotonic_ms();
        let loaded = self.load_app(&source, at)?;
        let loaded_ms = self.host.monotonic_ms().saturating_sub(started);
        if loaded.info().kind == AppKind::Command {
            return Err(Error::new(
                NOT_AN_APP,
                format!("`{app}` is a command, not an app({{ … }}) with a state"),
            )
            .label("a command")
            .help(format!(
                "call it in a pipeline, like `{app}`; `run` starts an app that ends with `export default app({{ name, init, update, view }})`"
            ))
            .at(at));
        }
        Ok((source, loaded, loaded_ms))
    }

    pub(crate) fn run_process(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, Some(1))?;
        let Some(arg) = c.args.first() else {
            return Err(Error::new(name::INTERNAL, "`run` has one argument").at(c.at));
        };
        let app = self.app_arg(arg)?;
        let at = arg.span;
        let record = self.app_record(&app, at)?;
        if record.as_ref().is_some_and(|r| r.running) {
            return Err(
                Error::new(RUNNING, format!("the app `{app}` is running already"))
                    .label("running")
                    .help(format!(
                        "send it a message with `app send {app} <msg>`, or stop it with `kill {app}`"
                    ))
                    .at(at),
            );
        }
        let (source, loaded, loaded_ms) = self.load_process(&app, at)?;
        let state = match &record {
            Some(record) => self.saved_state(&app, record, at)?,
            None => {
                let none = Value::Nothing;
                let value = self.invoke(
                    &*loaded,
                    &source,
                    Handler::Init,
                    &none,
                    &none,
                    loaded_ms,
                    at,
                )?;
                new_state(value, &app, Handler::Init, at)?
            }
        };
        let now = self.host.now();
        let saved = AppState {
            running: true,
            started: now,
            updated: now,
            state: state.to_json(),
        };
        self.save_record(&app, &saved, at)?;
        let shown = match self.view_app(&*loaded, &source, &state, loaded_ms, at)? {
            Some(Viewed::Text(text)) => Value::String(text),
            Some(Viewed::Tree) => Value::String(format!(
                "`{app}` runs: its surface is in the pane beside the terminal"
            )),
            None => state,
        };
        self.charge_copy(&shown)?;
        Ok(shown)
    }

    #[allow(
        clippy::indexing_slicing,
        reason = "the arity check makes sure both arguments are there"
    )]
    pub(crate) fn send(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(2, Some(2))?;
        let at = c.args[0].span;
        let app = self.app_arg(&c.args[0])?;
        let msg = self.expr(&c.args[1])?;
        let record = self.app_record(&app, at)?;
        let Some(record) = record.filter(|r| r.running) else {
            return Err(not_running(&app, at));
        };
        let (source, loaded, loaded_ms) = self.load_process(&app, at)?;
        let state = self.saved_state(&app, &record, at)?;
        let value = self.invoke(
            &*loaded,
            &source,
            Handler::Update,
            &state,
            &msg,
            loaded_ms,
            at,
        )?;
        let state = new_state(value, &app, Handler::Update, at)?;
        let saved = AppState {
            running: true,
            started: record.started,
            updated: self.host.now(),
            state: state.to_json(),
        };
        self.save_record(&app, &saved, at)?;
        self.view_app(&*loaded, &source, &state, loaded_ms, at)?;
        self.charge_copy(&state)?;
        Ok(state)
    }

    pub(crate) fn state(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, Some(1))?;
        let Some(arg) = c.args.first() else {
            return Err(Error::new(name::INTERNAL, "`app state` has one argument").at(c.at));
        };
        let app = self.app_arg(arg)?;
        match self.app_record(&app, arg.span)? {
            Some(record) => self.saved_state(&app, &record, arg.span),
            None => Err(Error::new(
                NOT_RUNNING,
                format!("the app `{}` has no state: it never ran", shown(&app)),
            )
            .label("no state")
            .help(format!("start it with `run {}`", shown(&app)))
            .at(arg.span)),
        }
    }

    pub(crate) fn names_app(&mut self, app: &str) -> bool {
        dream_kernel::abi::is_app_name(app)
            && (matches!(self.host.app_source(app), Ok(Some(_)))
                || matches!(self.host.app_state(app), Ok(Some(_))))
    }

    pub(crate) fn stop_process(&mut self, app: &str, at: Span) -> Result<Value, Error> {
        let record = self.app_record(app, at)?;
        let Some(record) = record.filter(|r| r.running) else {
            return Err(Error::new(
                name::NO_SUCH_PROCESS,
                format!("the app `{}` is not running", shown(app)),
            )
            .label("not running")
            .help("run `ps` to see the processes")
            .at(at));
        };
        let stopped = AppState {
            running: false,
            ..record
        };
        self.save_record(app, &stopped, at)?;
        self.show_app(app, SurfaceView::Closed);
        Ok(Value::Nothing)
    }
}
