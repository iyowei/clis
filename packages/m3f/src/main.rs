#![forbid(unsafe_code)]

use std::env;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use m3f::cli::args::{CliError, parse_args, prescan_output_prefs};
use m3f::cli::commands::{ExecOutput, execute};
use m3f::i18n::resolve_lang;

fn main() -> ExitCode {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let (json_hint, lang_hint) = prescan_output_prefs(&raw_args);
    let sig_lang = resolve_lang(lang_hint);
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancelled_cb = Arc::clone(&cancelled);

    let _ = ctrlc::set_handler(move || {
        cancelled_cb.store(true, Ordering::SeqCst);
        let msg = sig_lang.pick("操作已被 SIGINT 中断", "interrupted by SIGINT");
        let out = ExecOutput::err("CANCELLED", msg, 130, json_hint);
        if !out.stderr.is_empty() {
            eprintln!("{}", out.stderr);
        }
        std::process::exit(130);
    });

    let parsed = match parse_args(&raw_args) {
        Ok(p) => p,
        Err(CliError {
            code,
            message,
            hint,
            exit_code,
            json,
        }) => {
            let out = ExecOutput::err_with_hint(code, &message, hint.as_deref(), exit_code, json);
            if !out.stderr.is_empty() {
                eprintln!("{}", out.stderr);
            }
            return ExitCode::from(u8::try_from(out.exit_code).unwrap_or(1));
        }
    };

    if cancelled.load(Ordering::SeqCst) {
        let lang = resolve_lang(parsed.lang_override);
        let msg = lang.pick("操作已被 SIGINT 中断", "interrupted by SIGINT");
        let out = ExecOutput::err("CANCELLED", msg, 130, parsed.json);
        eprintln!("{}", out.stderr);
        return ExitCode::from(130);
    }

    let out = execute(&parsed);
    if !out.stdout.is_empty() {
        println!("{}", out.stdout);
    }
    if !out.stderr.is_empty() {
        eprintln!("{}", out.stderr);
    }
    ExitCode::from(u8::try_from(out.exit_code).unwrap_or(1))
}
