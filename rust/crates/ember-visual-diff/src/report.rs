//! Report output: per-case PNGs, `report.json` and a self-contained `index.html` (every image is an
//! inline data URI; no network, no external files) with side-by-side, slider and blink views.

use std::fmt::Write as _;
use std::path::Path;

use serde::Serialize;

use crate::diff::{DiffImages, Image, Metrics, Tolerance};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pass,
    Fail,
    /// No reference PNG / manifest entry for a Rust case.
    MissingReference,
    /// Reference exists but the Rust catalog has no case with that name.
    NotPorted,
    /// Rendering or loading failed.
    Error,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Fail => "fail",
            Status::MissingReference => "no reference",
            Status::NotPorted => "not ported",
            Status::Error => "error",
        }
    }
    fn class(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Fail => "fail",
            Status::MissingReference | Status::NotPorted => "skip",
            Status::Error => "err",
        }
    }
}

pub struct CaseImages {
    pub reference: Image,
    pub actual: Image,
    pub diff: DiffImages,
}

#[derive(Serialize)]
pub struct CaseResult {
    pub name: String,
    pub category: String,
    pub description: String,
    pub scheme: String,
    /// Case size in points.
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    pub status: Status,
    pub message: Option<String>,
    pub tolerance: Tolerance,
    pub metrics: Option<Metrics>,
    /// Wall time of the Rust render in milliseconds.
    pub render_ms: Option<f64>,
    #[serde(skip)]
    pub images: Option<CaseImages>,
}

#[derive(Serialize)]
pub struct Summary {
    pub total: usize,
    pub pass: usize,
    pub fail: usize,
    pub missing_reference: usize,
    pub not_ported: usize,
    pub error: usize,
}

pub fn summarize(cases: &[CaseResult]) -> Summary {
    let count = |s: Status| cases.iter().filter(|c| c.status == s).count();
    Summary {
        total: cases.len(),
        pass: count(Status::Pass),
        fail: count(Status::Fail),
        missing_reference: count(Status::MissingReference),
        not_ported: count(Status::NotPorted),
        error: count(Status::Error),
    }
}

/// Writes `<out>/cases/<name>/{reference,actual,diff,heatmap}.png`, `<out>/report.json` and
/// `<out>/index.html`. Returns the path of the HTML report.
pub fn write(out: &Path, title: &str, refs: &str, cases: &[CaseResult]) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    for c in cases {
        if let Some(imgs) = &c.images {
            let dir = out.join("cases").join(&c.name);
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            imgs.reference.write_png(&dir.join("reference.png"))?;
            imgs.actual.write_png(&dir.join("actual.png"))?;
            imgs.diff.diff.write_png(&dir.join("diff.png"))?;
            imgs.diff.heatmap.write_png(&dir.join("heatmap.png"))?;
        }
    }
    let summary = summarize(cases);
    let json = serde_json::json!({ "title": title, "references": refs, "summary": summary, "cases": cases });
    let jpath = out.join("report.json");
    std::fs::write(&jpath, serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", jpath.display()))?;
    let hpath = out.join("index.html");
    std::fs::write(&hpath, html(title, refs, &summary, cases)).map_err(|e| format!("{}: {e}", hpath.display()))?;
    Ok(hpath)
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

/// Element ids: case names are `[a-z0-9_]` by convention; anything else is hex-escaped.
fn anchor(name: &str) -> String {
    let mut o = String::from("c-");
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
            o.push(b as char);
        } else {
            let _ = write!(o, ".{b:02x}");
        }
    }
    o
}

pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for ch in bytes.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if ch.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if ch.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    o
}

fn data_uri(img: &Image) -> String {
    format!("data:image/png;base64,{}", base64(&img.encode_png()))
}

const CSS: &str = r#"
:root{--bg:#0e0e10;--fg:#e8e8e6;--mut:#8b8b89;--card:#17171a;--line:#2a2a2e;--pass:#34d399;--fail:#f87171;--skip:#a1a1a0;--err:#fbbf24;--acc:#f97316}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--fg);font:13px/1.45 -apple-system,BlinkMacSystemFont,"Helvetica Neue",sans-serif}
header{position:sticky;top:0;z-index:5;background:rgba(14,14,16,.94);backdrop-filter:blur(8px);border-bottom:1px solid var(--line);padding:12px 20px;display:flex;gap:18px;align-items:center;flex-wrap:wrap}
h1{font-size:15px;margin:0}h2{font-size:14px;margin:0}.mut{color:var(--mut)}code{font:12px ui-monospace,Menlo,monospace}
.pill{display:inline-block;padding:1px 8px;border-radius:999px;font-size:11px;font-weight:600;border:1px solid currentColor}
.pass{color:var(--pass)}.fail{color:var(--fail)}.skip{color:var(--skip)}.err{color:var(--err)}
main{padding:16px 20px 80px}table{border-collapse:collapse;width:100%;margin-bottom:24px}
th,td{text-align:left;padding:5px 8px;border-bottom:1px solid var(--line);white-space:nowrap}th{color:var(--mut);font-weight:500;position:sticky;top:54px;background:var(--bg)}
td.num,th.num{text-align:right;font-variant-numeric:tabular-nums}tr:hover td{background:#141417}a{color:var(--fg)}
section.case{background:var(--card);border:1px solid var(--line);border-radius:10px;padding:14px;margin:0 0 18px}
.head{display:flex;gap:12px;align-items:baseline;flex-wrap:wrap;margin-bottom:6px}.metrics{display:flex;gap:16px;flex-wrap:wrap;margin:6px 0 10px}
.tabs button,.ctl button,select{background:#222226;color:var(--fg);border:1px solid var(--line);border-radius:6px;padding:3px 10px;font:inherit;cursor:pointer}
.tabs button.on{border-color:var(--acc);color:var(--acc)}.ctl{display:flex;gap:12px;align-items:center;flex-wrap:wrap;margin:8px 0}
.grid{display:flex;gap:12px;flex-wrap:wrap;align-items:flex-start}figure{margin:0}figcaption{color:var(--mut);font-size:11px;margin-bottom:3px}
.stage{position:relative;display:inline-block;line-height:0;background:repeating-conic-gradient(#222 0 25%,#2c2c2c 0 50%) 0 0/16px 16px}
.stage img{display:block}.stage .top{position:absolute;left:0;top:0}.px img{image-rendering:pixelated}
.box{position:absolute;border:1.5px solid #ff2d55;box-shadow:0 0 0 1px rgba(0,0,0,.6);pointer-events:none}
.view{display:none}.view.on{display:block}input[type=range]{width:260px}.hide-boxes .box{display:none}
body.only-fail section.case.ok, body.only-fail tr.ok{display:none}
"#;

const JS: &str = r#"
function setZoom(z){document.querySelectorAll('img[data-w]').forEach(i=>{i.style.width=(i.dataset.w*z)+'px';i.style.height=(i.dataset.h*z)+'px'});
 document.body.classList.toggle('px',z>=2)}
function srcs(){for(const [k,v] of Object.entries(IMG)){document.querySelectorAll('img[data-k="'+k+'"]').forEach(i=>i.src=v)}}
function tab(id,v){const s=document.getElementById(id);s.querySelectorAll('.view').forEach(e=>e.classList.toggle('on',e.dataset.v===v));
 s.querySelectorAll('.tabs button').forEach(b=>b.classList.toggle('on',b.dataset.v===v))}
function slide(id,val){document.querySelector('#'+id+' .slider .top').style.clipPath='inset(0 0 0 '+val+'%)'}
const blinkers={};
function blink(id,on){clearInterval(blinkers[id]);const t=document.querySelector('#'+id+' .blinker .top');t.style.visibility='visible';
 if(on){blinkers[id]=setInterval(()=>{t.style.visibility=t.style.visibility==='hidden'?'visible':'hidden'},600)}}
function flip(id){clearInterval(blinkers[id]);const t=document.querySelector('#'+id+' .blinker .top');t.style.visibility=t.style.visibility==='hidden'?'visible':'hidden';
 const c=document.querySelector('#'+id+' .blinker-label');c.textContent=t.style.visibility==='hidden'?'SwiftUI reference':'Rust (ember-ui)'}
window.addEventListener('DOMContentLoaded',()=>{srcs();setZoom(1);document.querySelectorAll('.slider .top').forEach(t=>t.style.clipPath='inset(0 0 0 50%)')});
"#;

fn html(title: &str, refs: &str, s: &Summary, cases: &[CaseResult]) -> String {
    let mut h = String::with_capacity(1 << 20);
    let mut imgs: Vec<(String, String)> = Vec::new();
    let _ = write!(
        h,
        "<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content='width=device-width'><title>{t}</title><style>{CSS}</style></head><body>\
<header><h1>{t}</h1><span class=pass>{} pass</span><span class=fail>{} fail</span><span class=err>{} error</span><span class=skip>{} no reference · {} not ported</span>\
<span class=mut>{} cases · refs <code>{}</code></span>\
<label><input type=checkbox onchange=\"document.body.classList.toggle('only-fail',this.checked)\"> only problems</label>\
<label><input type=checkbox checked onchange=\"document.body.classList.toggle('hide-boxes',!this.checked)\"> diff boxes</label>\
<label>zoom <select onchange='setZoom(+this.value)'><option value=0.5>0.5×</option><option value=1 selected>1× (points)</option><option value=2>2× (pixels)</option><option value=4>4×</option></select></label></header><main>",
        s.pass,
        s.fail,
        s.error,
        s.missing_reference,
        s.not_ported,
        s.total,
        esc(refs),
        t = esc(title),
    );
    h.push_str("<table><tr><th>status</th><th>case</th><th>category</th><th>scheme</th><th class=num>size (pt)</th><th class=num>diff %</th><th class=num>tolerance %</th><th class=num>max Δ</th><th class=num>mean Δ</th><th class=num>AA px</th><th class=num>regions</th><th class=num>render ms</th></tr>");
    for c in cases {
        let ok = if c.status == Status::Pass { " class=ok" } else { "" };
        let (dp, md, mean, aa, nb) = match &c.metrics {
            Some(m) => (format!("{:.3}", m.diff_percent), m.max_channel_delta.to_string(), format!("{:.2}", m.mean_channel_delta), m.aa_pixels.to_string(), m.boxes.len().to_string()),
            None => Default::default(),
        };
        let _ = write!(
            h,
            "<tr{ok}><td><span class='pill {}'>{}</span></td><td><a href='#{}'>{}</a></td><td>{}</td><td>{}</td><td class=num>{}×{}</td><td class=num>{dp}</td><td class=num>{}</td><td class=num>{md}</td><td class=num>{mean}</td><td class=num>{aa}</td><td class=num>{nb}</td><td class=num>{}</td></tr>",
            c.status.class(),
            c.status.label(),
            anchor(&c.name),
            esc(&c.name),
            esc(&c.category),
            esc(&c.scheme),
            c.width,
            c.height,
            c.tolerance.max_diff_percent,
            c.render_ms.map(|t| format!("{t:.1}")).unwrap_or_default(),
        );
    }
    h.push_str("</table>");

    for c in cases {
        let id = anchor(&c.name);
        let ok = if c.status == Status::Pass { " ok" } else { "" };
        let _ = write!(
            h,
            "<section class='case{ok}' id='{id}'><div class=head><span class='pill {}'>{}</span><h2>{}</h2><span class=mut>{} · {} · {}×{} pt @{}x</span></div>",
            c.status.class(),
            c.status.label(),
            esc(&c.name),
            esc(&c.category),
            esc(&c.scheme),
            c.width,
            c.height,
            c.scale
        );
        if !c.description.is_empty() {
            let _ = write!(h, "<div class=mut>{}</div>", esc(&c.description));
        }
        if let Some(msg) = &c.message {
            let _ = write!(h, "<pre class=err>{}</pre>", esc(msg));
        }
        if let Some(m) = &c.metrics {
            let _ = write!(
                h,
                "<div class=metrics><span>diff <b>{:.3}%</b> ({} px, tolerance {}% at threshold {})</span><span>AA {} px</span><span>max Δ <b>{}</b>/255</span><span>mean Δ {:.2}</span><span>max perceptual {:.3}</span>{}</div>",
                m.diff_percent,
                m.diff_pixels,
                c.tolerance.max_diff_percent,
                c.tolerance.threshold,
                m.aa_pixels,
                m.max_channel_delta,
                m.mean_channel_delta,
                m.max_perceptual,
                m.size_mismatch.map(|(w, hh)| format!("<span class=fail>size mismatch: actual {w}×{hh} px vs reference {}×{} px</span>", m.width, m.height)).unwrap_or_default()
            );
            if !m.boxes.is_empty() {
                h.push_str("<div class=mut>regions (pt): ");
                for b in &m.boxes {
                    let _ = write!(h, "<code>[{:.1},{:.1} {:.1}×{:.1}; {} px]</code> ", b.x as f64 / c.scale, b.y as f64 / c.scale, b.width as f64 / c.scale, b.height as f64 / c.scale, b.pixels);
                }
                h.push_str("</div>");
            }
        }
        if let (Some(im), Some(m)) = (&c.images, &c.metrics) {
            let k = |kind: &str| format!("{}:{kind}", c.name);
            for (kind, img) in [("ref", &im.reference), ("act", &im.actual), ("diff", &im.diff.diff), ("heat", &im.diff.heatmap)] {
                imgs.push((k(kind), data_uri(img)));
            }
            // Images are displayed at point size (1× zoom); boxes are percentages of the reference.
            let img = |kind: &str, w: u32, hh: u32, class: &str| {
                format!("<img class='{class}' data-k='{}' data-w='{}' data-h='{}' alt='{kind}'>", esc(&k(kind)), w as f64 / c.scale, hh as f64 / c.scale)
            };
            let (rw, rh) = (im.reference.width, im.reference.height);
            let (aw, ah) = (im.actual.width, im.actual.height);
            let mut boxes = String::new();
            for b in &m.boxes {
                let _ = write!(
                    boxes,
                    "<div class=box style='left:{:.3}%;top:{:.3}%;width:{:.3}%;height:{:.3}%'></div>",
                    b.x as f64 * 100.0 / rw as f64,
                    b.y as f64 * 100.0 / rh as f64,
                    b.width as f64 * 100.0 / rw as f64,
                    b.height as f64 * 100.0 / rh as f64
                );
            }
            let _ = write!(
                h,
                "<div class=tabs><button class=on data-v=side onclick=\"tab('{id}','side')\">side by side</button> <button data-v=slider onclick=\"tab('{id}','slider')\">slider</button> <button data-v=blink onclick=\"tab('{id}','blink')\">toggle</button></div>\
<div class='view on' data-v=side><div class=grid>\
<figure><figcaption>SwiftUI reference</figcaption><div class=stage>{}{boxes}</div></figure>\
<figure><figcaption>Rust (ember-ui)</figcaption><div class=stage>{}{boxes}</div></figure>\
<figure><figcaption>diff (red = beyond tolerance, yellow = anti-aliasing)</figcaption><div class=stage>{}{boxes}</div></figure>\
<figure><figcaption>heatmap (perceptual Δ)</figcaption><div class=stage>{}</div></figure></div></div>\
<div class=view data-v=slider><div class=ctl><span class=mut>left: SwiftUI · right: Rust</span><input type=range min=0 max=100 value=50 oninput=\"slide('{id}',this.value)\"></div>\
<div class='stage slider'>{}{}{boxes}</div></div>\
<div class=view data-v=blink><div class=ctl><button onclick=\"flip('{id}')\">swap</button><label><input type=checkbox onchange=\"blink('{id}',this.checked)\"> blink</label><span class='blinker-label mut'>Rust (ember-ui)</span></div>\
<div class='stage blinker'>{}{}{boxes}</div></div>",
                img("ref", rw, rh, ""),
                img("act", aw, ah, ""),
                img("diff", rw, rh, ""),
                img("heat", rw, rh, ""),
                img("ref", rw, rh, ""),
                img("act", aw, ah, "top"),
                img("ref", rw, rh, ""),
                img("act", aw, ah, "top"),
            );
        }
        h.push_str("</section>");
    }
    h.push_str("</main><script>const IMG={");
    for (i, (k, v)) in imgs.iter().enumerate() {
        if i > 0 {
            h.push(',');
        }
        let _ = write!(h, "{}:\"{v}\"", serde_json::to_string(k).unwrap_or_default());
    }
    let _ = write!(h, "}};{JS}</script></body></html>");
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::compare;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (i, o) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(i.as_bytes()), o);
        }
    }

    #[test]
    fn html_is_self_contained() {
        let a = Image::filled(4, 4, [10, 10, 10, 255]);
        let mut b = a.clone();
        b.data[0] = 200;
        let tol = Tolerance::default();
        let (m, d) = compare(&a, &b, &tol);
        let case = CaseResult {
            name: "x<y".into(),
            category: "layout".into(),
            description: "d".into(),
            scheme: "dark".into(),
            width: 2.0,
            height: 2.0,
            scale: 2.0,
            status: Status::Fail,
            message: None,
            tolerance: tol,
            metrics: Some(m),
            render_ms: Some(1.0),
            images: Some(CaseImages { reference: a, actual: b, diff: d }),
        };
        let html = html("t", "refs", &summarize(std::slice::from_ref(&case)), std::slice::from_ref(&case));
        assert!(html.contains("data:image/png;base64,iVBOR"));
        assert!(!html.contains("src=\"http") && !html.contains("<link"));
        assert!(html.contains("x&lt;y") && html.contains("c-x.3cy"));
    }
}
