use crate::app::{self, CALL_TIME, MAX_INPUT, MEMORY, ParamType};
use crate::commands::{Args, fs_error};
use crate::error::{Error, name};
use crate::eval::{Eval, shown};
use crate::path;
use crate::value::Value;
use crate::{FsError, FsKind};

const NEW_TOOL_TEMPLATE: &str = include_str!("tool.ts");

const APPS_D_TS_TEMPLATE: &str = include_str!("apps.d.ts");

const MIB: usize = 1024 * 1024;

fn js_type(kind: ParamType) -> &'static str {
    match kind {
        ParamType::Any => "Value",
        ParamType::String => "string",
        ParamType::Int => "number | bigint",
        ParamType::Float => "number | Float",
        ParamType::Number => "number | bigint | Float",
        ParamType::Bool => "boolean",
        ParamType::Filesize => "Filesize",
        ParamType::Duration => "Duration",
        ParamType::Datetime => "Datetime",
        ParamType::List => "Value[]",
        ParamType::Record => "Record",
        ParamType::Table => "Record[]",
    }
}

pub(crate) fn apps_d_ts(version: &str) -> String {
    let param_types = ParamType::ALL
        .iter()
        .map(|t| format!("\"{}\"", t.name()))
        .collect::<Vec<_>>()
        .join(" | ");
    let param_values = ParamType::ALL
        .iter()
        .map(|t| format!("    {}: {};", t.name(), js_type(*t)))
        .collect::<Vec<_>>()
        .join("\n");
    let limits = format!(
        "a call runs at most {} s, with {} MiB of memory and {} MiB of input",
        CALL_TIME.as_secs(),
        MEMORY / MIB,
        MAX_INPUT / MIB
    );
    APPS_D_TS_TEMPLATE
        .replace("{{version}}", version)
        .replace("{{param_types}}", &param_types)
        .replace("{{param_values}}", &param_values)
        .replace("{{limits}}", &limits)
}

fn bad_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let why = if !app::is_app_name(name) {
        "a name is a letter, then letters, digits, `-` and `_` (at most 64)"
    } else if app::is_builtin_name(&lower) {
        "it is a builtin"
    } else if app::is_keyword(&lower) {
        "it is a keyword of the shell"
    } else if app::is_topic(&lower) {
        "it is a topic of `help`"
    } else {
        return None;
    };
    Some(format!("`{}` cannot be a tool's name: {why}", shown(name)))
}

impl Eval<'_> {
    pub(crate) fn new_tool(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, Some(1))?;
        let arg = c.args.first().ok_or_else(|| {
            Error::new(
                name::INTERNAL,
                "`new tool` has one argument after its arity check",
            )
            .at(c.at)
        })?;
        let tool = self.text_arg(arg, "a tool's name")?;
        if let Some(message) = bad_name(&tool) {
            let error = Error::new(name::BAD_ARGUMENT, message).label("not a tool's name");
            let help = if app::is_app_name(&tool) {
                format!("pick another name, such as `{}`", app::suggest(&tool))
            } else {
                "pick a name like `wordcount` or `my-tool`".to_owned()
            };
            return Err(error.help(help).at(arg.span));
        }
        let folder = path::join("/apps", &tool);
        let main = path::join(&folder, "main.ts");
        self.charge(2)?;
        let at = |e: FsError, p: &str| fs_error(e, p).at(arg.span);
        match self.vfs_stat(&folder) {
            Ok(e) if e.kind == FsKind::Dir => {}
            Ok(_) => return Err(at(FsError::NotADir, &folder)),
            Err(FsError::NotFound) => self.vfs_mkdir(&folder).map_err(|e| at(e, &folder))?,
            Err(e) => return Err(at(e, &folder)),
        }
        match self.vfs_stat(&main) {
            Err(FsError::NotFound) => {}
            Ok(_) => {
                return Err(at(FsError::Exists, &main)
                    .help(format!("edit it, or remove it first with `rm {main}`")));
            }
            Err(e) => return Err(at(e, &main)),
        }
        let text = NEW_TOOL_TEMPLATE.replace("{{name}}", &tool);
        self.charge_bytes(text.len() as u64)?;
        self.vfs_write(&main, text).map_err(|e| at(e, &main))?;
        Ok(Value::String(format!(
            "Made {main}. Run it with `{tool}`, and see its params with `help {tool}`."
        )))
    }
}
