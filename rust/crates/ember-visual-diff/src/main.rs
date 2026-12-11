//! `ember-visual-diff`: renders ember-ui cases offscreen and compares them with SwiftUI reference
//! renders from `rust/tools/swiftui-ref` (perceptual + per-pixel diff, HTML report).
//!
//! ```text
//! ember-visual-diff [run] --out <dir> [--area primitives|design|screens] [--cases <glob>[,<glob>…]] [--refs <dir>]… [--render-refs] [--title <t>] [--no-fail]
//! ember-visual-diff list [--area <a>] [--cases <glob>]
//! ember-visual-diff compare <reference.png> <actual.png> --out <dir> [--name <n>] [--scale 2] [--threshold 0.1] [--max-diff-percent 0.5]
//! ember-visual-diff selftest --out <dir>
//! ```

#[cfg(feature = "screens")]
mod anim;
mod catalog;
mod diff;
mod report;
mod selftest;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use ember_ui::prelude::*;

use crate::diff::{compare, Image, Tolerance};
use crate::report::{CaseImages, CaseResult, Status};

const SCALE: f64 = 2.0;
const USAGE: &str = "usage:
  ember-visual-diff [run] --out <dir> [--area primitives|design|screens] [--cases <glob>[,<glob>...]] [--refs <dir>]... [--render-refs] [--title <t>] [--no-fail]
  ember-visual-diff list [--area <a>] [--cases <glob>]
  ember-visual-diff compare <reference.png> <actual.png> --out <dir> [--name <n>] [--scale <s>] [--threshold <t>] [--max-diff-percent <p>]
  ember-visual-diff selftest --out <dir>
--refs defaults to $EMBER_VISUAL_REFS or rust/target/swiftui-ref-out; --render-refs (re)builds rust/tools/swiftui-ref and renders into the first --refs dir.";

fn rust_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Args {
    positional: Vec<String>,
    flags: HashMap<String, Vec<String>>,
}

impl Args {
    fn parse(raw: impl Iterator<Item = String>) -> Result<Args, String> {
        const SWITCHES: [&str; 3] = ["--render-refs", "--no-fail", "--help"];
        let mut positional = Vec::new();
        let mut flags: HashMap<String, Vec<String>> = HashMap::new();
        let mut it = raw.peekable();
        while let Some(a) = it.next() {
            if let Some(stripped) = a.strip_prefix("--") {
                if let Some((k, v)) = stripped.split_once('=') {
                    flags.entry(format!("--{k}")).or_default().push(v.to_string());
                } else if SWITCHES.contains(&a.as_str()) {
                    flags.entry(a).or_default();
                } else {
                    let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
                    flags.entry(a).or_default().push(v);
                }
            } else {
                positional.push(a);
            }
        }
        Ok(Args { positional, flags })
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.flags.get(k).and_then(|v| v.last()).map(String::as_str)
    }
    fn all(&self, k: &str) -> Vec<String> {
        self.flags.get(k).cloned().unwrap_or_default()
    }
    fn has(&self, k: &str) -> bool {
        self.flags.contains_key(k)
    }
    fn f64(&self, k: &str, default: f64) -> Result<f64, String> {
        self.get(k).map_or(Ok(default), |v| v.parse().map_err(|_| format!("{k}: not a number: {v}")))
    }
}

fn main() -> ExitCode {
    // Cases may touch preferences (language/theme pickers, onboarding flags): never the real
    // Ember RS domain. Set before anything reads prefs; still single-threaded here.
    if std::env::var_os("EMBER_DEFAULTS_SUITE").is_none() {
        // SAFETY: no other threads exist yet.
        unsafe { std::env::set_var("EMBER_DEFAULTS_SUITE", "com.kslff.ember.rs.visual-diff-tests") };
    }
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if args.has("--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let cmd = args.positional.first().map(String::as_str).unwrap_or("run");
    let res = match cmd {
        "run" => run(&args),
        "list" => list(&args),
        "compare" => compare_files(&args),
        "selftest" => out_dir(&args).and_then(|o| selftest::run(&o)),
        #[cfg(feature = "screens")]
        "anim" => anim_cmd(&args),
        other => Err(format!("unknown command {other}\n{USAGE}")),
    };
    match res {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

/// `anim capture --out <dir> [--cases …]` | `anim report [--swift <dir>] --rust <dir> --out <dir> [--cases …]`.
#[cfg(feature = "screens")]
fn anim_cmd(args: &Args) -> Result<bool, String> {
    let filter = args.get("--cases");
    match args.positional.get(1).map(String::as_str) {
        Some("capture") => {
            register_ember_fonts()?;
            anim::capture_all(&out_dir(args)?, filter, matches).map(|_| true)
        }
        Some("report") => {
            let swift = args.get("--swift").map(PathBuf::from).unwrap_or_else(anim::default_swift_dir);
            let rust = args.get("--rust").map(PathBuf::from).ok_or("--rust <dir> is required")?;
            anim::report(&swift, &rust, &out_dir(args)?, filter, matches)
        }
        _ => Err("usage: ember-visual-diff anim capture --out <dir> [--cases …] | anim report [--swift <dir>] --rust <dir> --out <dir> [--cases …]".into()),
    }
}

fn out_dir(args: &Args) -> Result<PathBuf, String> {
    args.get("--out").map(PathBuf::from).ok_or_else(|| format!("--out <dir> is required\n{USAGE}"))
}

/// `*` / `?` wildcard match; `pats` is a comma-separated list (any match wins).
fn matches(pats: &str, name: &str) -> bool {
    fn one(p: &[u8], s: &[u8]) -> bool {
        let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
        while si < s.len() {
            if pi < p.len() && (p[pi] == b'?' || p[pi] == s[si]) {
                pi += 1;
                si += 1;
            } else if pi < p.len() && p[pi] == b'*' {
                star = Some(pi);
                pi += 1;
                mark = si;
            } else if let Some(sp) = star {
                pi = sp + 1;
                mark += 1;
                si = mark;
            } else {
                return false;
            }
        }
        p[pi..].iter().all(|&c| c == b'*')
    }
    pats.split(',').map(str::trim).filter(|p| !p.is_empty()).any(|p| one(p.as_bytes(), name.as_bytes()))
}

/// The catalog, optionally restricted to `--area`.
fn selected_cases(args: &Args) -> Result<Vec<catalog::Case>, String> {
    match args.get("--area") {
        None => Ok(catalog::all()),
        Some(a) => catalog::area(a).ok_or_else(|| format!("unknown --area {a} (primitives, design, screens; screens needs --features screens)")),
    }
}

fn list(args: &Args) -> Result<bool, String> {
    let pats = args.get("--cases").unwrap_or("*");
    for c in selected_cases(args)?.iter().filter(|c| matches(pats, c.name)) {
        let scheme = if c.scheme == ColorScheme::Dark { "dark" } else { "light" };
        println!("{}\t{}x{}\t{scheme}", c.name, c.width, c.height);
    }
    Ok(true)
}

/// One `manifest.json` entry of a swiftui-ref render directory.
#[derive(Clone)]
struct RefEntry {
    dir: PathBuf,
    category: String,
    scheme: String,
    width: f64,
    height: f64,
    description: String,
}

fn load_manifests(dirs: &[PathBuf]) -> Result<(Vec<String>, HashMap<String, RefEntry>), String> {
    let mut order = Vec::new();
    let mut map = HashMap::new();
    for dir in dirs {
        let path = dir.join("manifest.json");
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e} (render references with --render-refs)", path.display()))?;
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        for e in v.as_array().ok_or_else(|| format!("{}: not an array", path.display()))? {
            let s = |k: &str| e.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
            let n = |k: &str| e.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
            let name = s("name");
            if name.is_empty() || map.contains_key(&name) {
                continue;
            }
            order.push(name.clone());
            map.insert(
                name,
                RefEntry { dir: dir.clone(), category: s("category"), scheme: s("scheme"), width: n("width"), height: n("height"), description: s("description") },
            );
        }
    }
    Ok((order, map))
}

fn render_refs(into: &Path) -> Result<(), String> {
    let tool_dir = rust_root().join("target/UIVerify/swiftui-ref");
    let status = std::process::Command::new("bash")
        .arg(rust_root().join("tools/swiftui-ref/build.sh"))
        .env("OUT", &tool_dir)
        .status()
        .map_err(|e| format!("swiftui-ref build: {e}"))?;
    if !status.success() {
        return Err(format!("swiftui-ref build failed ({status})"));
    }
    let status = std::process::Command::new(tool_dir.join("swiftui-ref"))
        .arg("render")
        .arg(into)
        .status()
        .map_err(|e| format!("swiftui-ref render: {e}"))?;
    if !status.success() {
        return Err(format!("swiftui-ref render failed ({status})"));
    }
    Ok(())
}

fn scheme_name(s: ColorScheme) -> &'static str {
    match s {
        ColorScheme::Dark => "dark",
        ColorScheme::Light => "light",
    }
}

/// `ember_ui::RgbaImage` (premultiplied) → straight-alpha diff image.
pub(crate) fn straight(img: &RgbaImage) -> Image {
    let s = img.unpremultiplied();
    Image::new(s.width, s.height, s.data)
}

fn run(args: &Args) -> Result<bool, String> {
    let out = out_dir(args)?;
    let pats = args.get("--cases").unwrap_or("*").to_string();
    let mut refs: Vec<PathBuf> = args.all("--refs").into_iter().map(PathBuf::from).collect();
    if refs.is_empty() {
        refs.push(std::env::var_os("EMBER_VISUAL_REFS").map(PathBuf::from).unwrap_or_else(|| rust_root().join("target/swiftui-ref-out")));
    }
    if args.has("--render-refs") {
        render_refs(&refs[0])?;
    }
    register_ember_fonts()?;
    let (ref_order, manifest) = load_manifests(&refs)?;
    let cases = selected_cases(args)?;
    let mut results = Vec::new();
    let mut ok = true;
    for case in cases.iter().filter(|c| matches(&pats, c.name)) {
        let r = run_case(case, manifest.get(case.name));
        println!(
            "{:<12} {:<40} {}",
            format!("{:?}", r.status),
            r.name,
            r.metrics.as_ref().map(|m| format!("diff {:.3}% max Δ {} regions {}", m.diff_percent, m.max_channel_delta, m.boxes.len())).or_else(|| r.message.clone()).unwrap_or_default()
        );
        ok &= !matches!(r.status, Status::Fail | Status::Error);
        results.push(r);
    }
    let catalog_names: Vec<&str> = catalog::all().iter().map(|c| c.name).collect();
    for name in ref_order.iter().filter(|n| matches(&pats, n) && !catalog_names.contains(&n.as_str())) {
        let e = &manifest[name];
        results.push(CaseResult {
            name: name.clone(),
            category: e.category.clone(),
            description: e.description.clone(),
            scheme: e.scheme.clone(),
            width: e.width,
            height: e.height,
            scale: SCALE,
            status: Status::NotPorted,
            message: Some("reference exists, no Rust case in the catalog".into()),
            tolerance: Tolerance::default(),
            metrics: None,
            render_ms: None,
            images: None,
        });
    }
    if results.is_empty() {
        return Err(format!("no case matches {pats:?}"));
    }
    let title = args.get("--title").map(str::to_string).unwrap_or_else(|| format!("ember-ui visual diff — {pats}"));
    let refs_label = refs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ");
    let html = report::write(&out, &title, &refs_label, &results)?;
    let s = report::summarize(&results);
    println!(
        "{} cases: {} pass, {} fail, {} error, {} no reference, {} not ported\nreport: {}",
        s.total,
        s.pass,
        s.fail,
        s.error,
        s.missing_reference,
        s.not_ported,
        html.display()
    );
    Ok(ok || args.has("--no-fail"))
}

fn run_case(case: &catalog::Case, entry: Option<&RefEntry>) -> CaseResult {
    let mut r = CaseResult {
        name: case.name.to_string(),
        category: entry.map(|e| e.category.clone()).unwrap_or_default(),
        description: entry.map(|e| e.description.clone()).unwrap_or_default(),
        scheme: scheme_name(case.scheme).into(),
        width: case.width,
        height: case.height,
        scale: SCALE,
        status: Status::Error,
        message: None,
        tolerance: case.tolerance,
        metrics: None,
        render_ms: None,
        images: None,
    };
    let Some(e) = entry else {
        r.status = Status::MissingReference;
        r.message = Some("no manifest entry in the reference directories".into());
        return r;
    };
    if e.width != case.width || e.height != case.height || e.scheme != r.scheme {
        r.message = Some(format!(
            "case/reference mismatch: Rust {}×{} {} vs SwiftUI {}×{} {}",
            case.width, case.height, r.scheme, e.width, e.height, e.scheme
        ));
        return r;
    }
    let reference = match Image::read_png(&e.dir.join(format!("{}.png", case.name))) {
        Ok(i) => i,
        Err(err) => {
            r.status = Status::MissingReference;
            r.message = Some(err);
            return r;
        }
    };
    let opts = SnapshotOptions { proposal: Some(Size::new(case.width, case.height)), scale: SCALE, color_scheme: case.scheme, time: None };
    let t = Instant::now();
    let shot = snapshot(case.framed(), &opts);
    r.render_ms = Some(t.elapsed().as_secs_f64() * 1000.0);
    let actual = match shot {
        Ok(img) => straight(&img),
        Err(err) => {
            r.message = Some(format!("render failed: {err}"));
            return r;
        }
    };
    let (m, d) = compare(&reference, &actual, &case.tolerance);
    r.status = if m.pass { Status::Pass } else { Status::Fail };
    r.metrics = Some(m);
    r.images = Some(CaseImages { reference, actual, diff: d });
    r
}

fn compare_files(args: &Args) -> Result<bool, String> {
    let [_, a, b] = args.positional.as_slice() else {
        return Err(format!("compare needs <reference.png> <actual.png>\n{USAGE}"));
    };
    let out = out_dir(args)?;
    let tol = Tolerance {
        threshold: args.f64("--threshold", Tolerance::default().threshold)?,
        max_diff_percent: args.f64("--max-diff-percent", Tolerance::default().max_diff_percent)?,
        include_aa: false,
    };
    let scale = args.f64("--scale", SCALE)?;
    let reference = Image::read_png(Path::new(a))?;
    let actual = Image::read_png(Path::new(b))?;
    let name = args.get("--name").map(str::to_string).unwrap_or_else(|| Path::new(b).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let (m, d) = compare(&reference, &actual, &tol);
    println!("{name}: diff {:.3}% ({} px), AA {} px, max Δ {}, regions {}", m.diff_percent, m.diff_pixels, m.aa_pixels, m.max_channel_delta, m.boxes.len());
    let pass = m.pass;
    let r = CaseResult {
        name,
        category: "compare".into(),
        description: format!("{a} ↔ {b}"),
        scheme: String::new(),
        width: reference.width as f64 / scale,
        height: reference.height as f64 / scale,
        scale,
        status: if pass { Status::Pass } else { Status::Fail },
        message: None,
        tolerance: tol,
        metrics: Some(m),
        render_ms: None,
        images: Some(CaseImages { reference, actual, diff: d }),
    };
    let html = report::write(&out, "ember-visual-diff compare", a, &[r])?;
    println!("report: {}", html.display());
    Ok(pass)
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn glob_matching() {
        assert!(matches("*", "anything"));
        assert!(matches("text_*", "text_wrap_ru"));
        assert!(!matches("text_*", "shape_fill"));
        assert!(matches("ds_*_dark,shadow_?ard", "shadow_card"));
        assert!(matches("*_light", "ds_toggle_on_light"));
        assert!(!matches("", "x"));
    }
}
