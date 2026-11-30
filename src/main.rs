use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!("usage: aspic convert <in.pdf> -o <out.pdf> [--part 1|2|3] [--level b|u] [--report]");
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
