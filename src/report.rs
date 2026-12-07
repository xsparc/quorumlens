//! Portable incident reports. All observations are escaped as text; no remote assets.
use std::{fs::OpenOptions, io::Write, path::Path};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::history::{CheckResult, History, Verdict};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub step: u64,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scenario {
    pub name: String,
    pub early_ack: bool,
    pub history: History,
    pub check: CheckResult,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub schema_version: u32,
    pub model: String,
    pub scenarios: Vec<Scenario>,
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn html(report: &Report) -> String {
    let mut page = String::from(
        r#"<!doctype html><html lang="en"><head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>QuorumLens · Crash recovery investigation</title><style>
:root{color-scheme:light;--ink:#172d42;--muted:#4b6174;--line:#cedae3;--paper:#f3f6f9}
*{box-sizing:border-box}body{margin:0;background:var(--paper);color:var(--ink);font:16px/1.6 system-ui,sans-serif}
header{background:#132a40;color:#fff;padding:48px max(24px,calc((100vw - 1100px)/2))}
header p{max-width:760px;color:#cbdbe7}h1{font-size:clamp(30px,5vw,48px);line-height:1.15;margin:16px 0}h2{line-height:1.25}
.eyebrow{font-size:13px;font-weight:700;letter-spacing:.12em;text-transform:uppercase;color:#78d8d0}
main{max-width:1150px;padding:30px 24px;margin:auto}.intro{margin-bottom:28px}.grid{display:grid;grid-template-columns:1fr 1fr;gap:22px}
article{background:white;border:1px solid var(--line);border-radius:16px;overflow:hidden}.top{padding:24px;border-bottom:1px solid var(--line)}
.badge{display:inline-block;font-size:12px;font-weight:750;border-radius:30px;padding:5px 12px;background:#e6edf3}
.fail{color:#9f2132;background:#ffe7eb}.pass{color:#11624e;background:#def5ec}.unknown{color:#774c00;background:#fff1cc}
.content{padding:8px 24px 24px}ol{list-style:none;padding:0}li{position:relative;border-left:2px solid #c8d9e6;padding:0 0 24px 22px;margin-left:10px}
li:before{content:'';position:absolute;width:10px;height:10px;border-radius:50%;background:#237f89;left:-6px;top:7px}
li:last-child{padding-bottom:0}small{display:block;color:var(--muted);font-size:12px;font-weight:650}.note{border-left:4px solid #237f89;padding:12px 18px;background:#e5f0f3;margin:28px 0}
details{border-top:1px solid var(--line);padding-top:16px}summary{cursor:pointer;font-weight:650}pre{font:12px/1.55 ui-monospace,monospace;white-space:pre-wrap;overflow-wrap:anywhere;background:#f2f6f8;padding:14px;border-radius:8px}
footer{font-size:13px;color:var(--muted);margin:24px 0}code{font-family:ui-monospace,monospace}a{color:#16577d}
@media(max-width:750px){.grid{grid-template-columns:1fr}header{padding:32px 24px}}
</style></head><body><header><div class="eyebrow">QuorumLens / storage investigation</div>
<h1>The write that disappeared.</h1><p>One acknowledgement. Three replicas. Two persistence boundaries.
Follow the same controlled crash scenario through a deliberately faulty adapter and its correct counterpart.</p>
</header><main><p class="intro">Each result comes from client operations against a real OpenRaft cluster using a modeled disk.
The checker searches for a legal sequential explanation of the observed history.</p><div class="grid">"#,
    );
    for scenario in &report.scenarios {
        let (class, label) = match scenario.check.verdict {
            Verdict::Pass => ("pass", "HISTORY CONSISTENT"),
            Verdict::Fail => ("fail", "VIOLATION DETECTED"),
            Verdict::Unknown => ("unknown", "ANALYSIS INCONCLUSIVE"),
        };
        page.push_str(&format!("<article><div class=\"top\"><span class=\"badge {class}\">{label}</span><h2>{}</h2><p>{}</p></div><div class=\"content\"><ol>",
            escape(&scenario.name), if scenario.early_ack {
                "Intentional test fault: the storage adapter acknowledges writes before making them durable."
            } else { "The adapter makes log writes durable before reporting persistence." }));
        for event in &scenario.events {
            page.push_str(&format!(
                "<li><small>STEP {}</small>{}</li>",
                event.step,
                escape(&event.description)
            ));
        }
        page.push_str(&format!("</ol><p>{}</p><details><summary>Inspect client history and checker result</summary><pre>{}</pre><pre>{}</pre></details></div></article>",
            escape(&scenario.check.reason), escape(&serde_json::to_string_pretty(&scenario.history).expect("history serialization")),
            escape(&serde_json::to_string_pretty(&scenario.check).expect("result serialization"))));
    }
    page.push_str(&format!("</div><aside class=\"note\"><strong>What this experiment establishes</strong><br>{}</aside>", escape(&report.model)));
    page.push_str("<footer>Native process restarts and physical power-loss behavior are separate validation questions.
 A finite passing history is not proof of all possible executions. This report uses synthetic data and no network assets.</footer></main></body></html>");
    page
}

pub fn write(dir: &Path, report: &Report) -> Result<()> {
    for (name, bytes) in [
        ("report.json", serde_json::to_vec_pretty(report)?),
        ("report.html", html(report).into_bytes()),
    ] {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(name))?;
        file.write_all(&bytes)?;
    }
    for scenario in &report.scenarios {
        let name = if scenario.early_ack {
            "faulty-history.json"
        } else {
            "correct-history.json"
        };
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(name))?;
        file.write_all(&serde_json::to_vec_pretty(&scenario.history)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_escapes_observations_and_has_no_scripts() {
        let report = Report {
            schema_version: 1,
            model: "<script>bad</script>".into(),
            scenarios: vec![],
        };
        let page = html(&report);
        assert!(!page.contains("<script>"));
        assert!(page.contains("&lt;script&gt;bad&lt;/script&gt;"));
        assert!(page.contains("default-src 'none'"));
    }
}
