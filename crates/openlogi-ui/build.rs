//! Compile the same rust-i18n catalog into read-only data shared by all hosts.
//! A separate map.insert expression per entry per language exhausted the
//! default Windows debug stack once the notification editor grew.
use std::io::{BufWriter, Write as _};
use std::{env, fs::File, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=locales");
    let locales = rust_i18n_support::try_load_locales("locales", |_| false, true)?;
    let path = PathBuf::from(env::var("OUT_DIR")?).join("catalog.rs");
    let mut out = BufWriter::new(File::create(path)?);
    writeln!(out, "&[")?;
    for (locale, entries) in locales {
        writeln!(out, "({locale:?}, &[")?;
        for (key, value) in entries {
            writeln!(out, "({key:?}, {value:?}),")?;
        }
        writeln!(out, "]),")?;
    }
    writeln!(out, "]")?;
    out.flush()?;
    Ok(())
}
