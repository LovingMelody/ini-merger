use std::collections::HashSet;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use clap::Parser;
use ini::Ini;

#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
    /// Base file to apply changes to
    origin: PathBuf,
    /// File output
    output: PathBuf,
    /// Files to apply, in order (later files win)
    modifiers: Vec<PathBuf>,
}

// No quote/escape handling, values are copied as-is. Writing has to use
// EscapePolicy::Nothing to match, otherwise backslashes double every run.
const PARSE_OPTION: ini::ParseOption = ini::ParseOption {
    enabled_quote: false,
    enabled_escape: false,
    enabled_preserve_key_leading_whitespace: false,
    enabled_indented_mutiline_value: true,
};

const MARKER: char = '\u{E000}';

// rust-ini always treats `\` at the end of a line as a continuation, so
// `SavePath=.\screenshots\` eats the next line. Stick MARKER in between and
// strip it again in render().
fn mark_line_ends(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '\\' {
            match chars.peek() {
                Some('\n' | '\r') => out.push(MARKER),
                // backslashes come in pairs as far as the parser is concerned
                Some(_) => out.extend(chars.next()),
                None => {}
            }
        }
    }
    out
}

fn parse(text: &str) -> Result<Ini, Box<dyn Error>> {
    if text.contains(MARKER) {
        return Err("file contains U+E000, can't handle that".into());
    }
    Ok(Ini::load_from_str_opt(&mark_line_ends(text), PARSE_OPTION)?)
}

fn load(path: &Path) -> Result<Ini, Box<dyn Error>> {
    fs::read_to_string(path)
        .map_err(Box::from)
        .and_then(|text| parse(&text))
        .map_err(|e| format!("{}: {e}", path.display()).into())
}

fn render(ini: &Ini) -> String {
    let mut buf = Vec::new();
    ini.write_to_policy(&mut buf, ini::EscapePolicy::Nothing)
        .unwrap();
    String::from_utf8(buf).unwrap().replace(MARKER, "")
}

// A key in the modifier replaces every value the base has for it, so
// repeated keys (Plugin=a, Plugin=b) end up as a list.
fn merge(base: &mut Ini, modifier: &Ini) {
    let mut seen = HashSet::new();
    for (sec, prop) in modifier {
        let dst = base
            .entry(sec.map(String::from))
            .or_insert_with(Default::default);
        for (k, v) in prop.iter() {
            if seen.insert((sec, k)) {
                dst.remove_all(k).for_each(drop);
            }
            dst.append(k, v);
        }
    }
}

fn run(args: Args) -> Result<(), Box<dyn Error>> {
    eprintln!("Reading {}", args.origin.display());
    let mut ini = load(&args.origin)?;

    for path in &args.modifiers {
        eprintln!("Applying {}", path.display());
        merge(&mut ini, &load(path)?);
    }

    eprintln!("Writing {}", args.output.display());
    fs::write(&args.output, render(&ini)).map_err(|e| format!("{}: {e}", args.output.display()))?;
    Ok(())
}

fn main() {
    if let Err(e) = run(Args::parse()) {
        eprintln!("ini-merger: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(base: &str, modifiers: &[&str]) -> String {
        let mut ini = parse(base).unwrap();
        for m in modifiers {
            merge(&mut ini, &parse(m).unwrap());
        }
        render(&ini)
    }

    #[test]
    fn backslashes() {
        let base = "[GENERAL]\nEffectSearchPaths=.\\reshade-shaders\\Shaders\\**\n";
        let once = merged(base, &[]);
        assert!(once.contains("EffectSearchPaths=.\\reshade-shaders\\Shaders\\**"));
        assert_eq!(once, merged(&once, &[]));
    }

    #[test]
    fn trailing_backslash() {
        let out = merged("[S]\nDir=.\\shots\\\nNext=1\n", &[]);
        assert!(out.contains("Dir=.\\shots\\\n"));
        assert!(out.contains("Next=1"));
        assert!(!out.contains(MARKER));

        let out = merged("[S]\r\nDir=.\\\r\nNext=1\r\n", &[]);
        assert!(out.contains("Dir=.\\"));
        assert!(out.contains("Next=1"));

        let out = merged("[S]\nShare=\\\\server\\\\\nNext=1\n", &[]);
        assert!(out.contains("Share=\\\\server\\\\\n"));
        assert!(out.contains("Next=1"));
    }

    #[test]
    fn quotes() {
        let out = merged("[GENERAL]\nTitle=\"My Game\"\n", &[]);
        assert!(out.contains("Title=\"My Game\""));
    }

    #[test]
    fn last_modifier_wins() {
        let out = merged(
            "[INPUT]\nKeyOverlay=36,0,0,0\nKeyReload=0,0,0,0\n",
            &[
                "[INPUT]\nKeyOverlay=113,0,0,0\n",
                "[INPUT]\nKeyOverlay=45,0,0,0\n",
            ],
        );
        assert!(out.contains("KeyOverlay=45,0,0,0"));
        assert!(!out.contains("KeyOverlay=113"));
        assert!(!out.contains("KeyOverlay=36"));
        assert!(out.contains("KeyReload=0,0,0,0"));
    }

    #[test]
    fn repeated_keys() {
        let out = merged(
            "[GENERAL]\nPlugin=old.addon\n",
            &["[GENERAL]\nPlugin=a.addon\nPlugin=b.addon\n"],
        );
        assert!(out.contains("Plugin=a.addon\nPlugin=b.addon"));
        assert!(!out.contains("old.addon"));
    }

    #[test]
    fn new_section() {
        let out = merged("[GENERAL]\nA=1\n", &["[NEW]\nB=2\n"]);
        assert!(out.contains("[GENERAL]\nA=1"));
        assert!(out.contains("[NEW]\nB=2"));
    }
}
