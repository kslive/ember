//! `ember-dev-import`: clones the installed Ember's data into the "Ember RS" dev locations
//! (see `ember_store::dev_import`). Wrapped by `rust/scripts/dev-import.sh`.

fn main() {
    match ember_store::dev_import::run() {
        Ok(report) => {
            for l in &report.lines {
                println!("{l}");
            }
            if !report.secret_reencrypted {
                println!("note: no DeepSeek key was re-encrypted");
            }
        }
        Err(e) => {
            eprintln!("ember-dev-import: {e}");
            std::process::exit(1);
        }
    }
}
