use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!("usage: aspic convert <in.pdf> -o <out.pdf> [--part 1|2|3] [--level b|u] [--password PW]\n          [--attach FILE[:Relationship]] [--facturx invoice.xml] [--report] [--report-json FILE]");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|s| s.as_str()) != Some("convert") {
        return usage();
    }
    let mut input = None;
    let mut output = None;
    let mut opts = aspic::Options::default();
    let mut report = false;
    let mut report_json: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                i += 1;
                output = args.get(i).cloned();
            }
            "--part" => {
                i += 1;
                opts.part = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(2);
            }
            "--level" => {
                i += 1;
                opts.conformance = args.get(i).and_then(|s| s.chars().next()).unwrap_or('b').to_ascii_uppercase();
            }
            "--report" => report = true,
            "--attach" => {
                i += 1;
                let Some(spec) = args.get(i) else { return usage() };
                let (path, rel) = match spec.rsplit_once(':') {
                    Some((p, r)) if ["Source", "Data", "Alternative", "Supplement", "Unspecified"].contains(&r) => (p.to_string(), r.to_string()),
                    _ => (spec.clone(), "Unspecified".to_string()),
                };
                let Ok(data) = std::fs::read(&path) else {
                    eprintln!("error: cannot read {path}");
                    return ExitCode::from(1);
                };
                let name = std::path::Path::new(&path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or(path.clone());
                opts.attachments.push(aspic::attach::Attachment { mime: aspic::attach::mime_for(&name).into(), name, data, relationship: rel, description: String::new() });
                opts.part = 3;
            }
            "--facturx" | "--zugferd" => {
                i += 1;
                let Some(path) = args.get(i) else { return usage() };
                let Ok(data) = std::fs::read(path) else {
                    eprintln!("error: cannot read {path}");
                    return ExitCode::from(1);
                };
                let Some(level) = aspic::attach::facturx_level(&data) else {
                    eprintln!("error: {path} is not a Cross Industry Invoice (Factur-X / ZUGFeRD)");
                    return ExitCode::from(1);
                };
                let name = if level == "XRECHNUNG" { "xrechnung.xml" } else { "factur-x.xml" }.to_string();
                let rel = if level == "MINIMUM" || level == "BASIC WL" { "Data" } else { "Alternative" };
                opts.attachments.push(aspic::attach::Attachment {
                    name: name.clone(),
                    data,
                    mime: "text/xml".into(),
                    relationship: rel.into(),
                    description: "Factur-X/ZUGFeRD invoice".into(),
                });
                opts.facturx = Some(aspic::attach::FacturX { level, file_name: name });
                opts.part = 3;
            }
            "--password" => {
                i += 1;
                opts.password = args.get(i).cloned().unwrap_or_default();
            }
            "--report-json" => {
                i += 1;
                report_json = args.get(i).cloned();
            }
            s if !s.starts_with('-') && input.is_none() => input = Some(s.to_string()),
            _ => return usage(),
        }
        i += 1;
    }
    let (Some(input), Some(output)) = (input, output) else { return usage() };
    let data = match std::fs::read(&input) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: {input}: {e}");
            return ExitCode::from(1);
        }
    };
    match aspic::convert(&data, &opts) {
        Ok((out, rep)) => {
            if let Err(e) = std::fs::write(&output, out) {
                eprintln!("error: {output}: {e}");
                return ExitCode::from(1);
            }
            if let Some(p) = &report_json {
                let _ = std::fs::write(p, rep.to_json());
            }
            if report {
                for (k, v) in &rep.fixes {
                    eprintln!("{v:6}  {k}");
                }
                for w in &rep.warnings {
                    eprintln!("warning: {w}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}
