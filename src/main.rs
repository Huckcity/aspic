//! aspic: convert PDF files to PDF/A from the command line.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

// musl's allocator takes a global lock, so with it folder mode got slower with more jobs (#4).
#[cfg(target_env = "musl")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const HELP: &str = "aspic - convert PDF files to PDF/A (veraPDF-validated archival PDF)

USAGE:
    aspic convert <IN.pdf|DIR>... -o <OUT.pdf|DIR> [options]

OPTIONS:
    -o, --output PATH        output file, or a directory when converting several files
    --part 1|2|3             PDF/A part (default 2)
    --level b|u              conformance level: b (visual) or u (visual + Unicode text); default b
    --password PW            password for encrypted input
    --attach FILE[:REL]      embed FILE (implies --part 3); REL is Source, Data, Alternative,
                             Supplement or Unspecified
    --facturx INVOICE.xml    embed a Factur-X / ZUGFeRD / XRechnung invoice (implies --part 3)
    --font-dir DIR           extra directory searched for fonts that are not embedded
    --no-system-fonts        only use bundled substitute fonts
    -j, --jobs N             files converted in parallel (default: number of CPUs)
    --report                 print what was fixed
    --report-json FILE       write the fix report as JSON (single file only)
    -q, --quiet              print nothing but errors
    -V, --version            print the version

EXIT CODES:
    0 all files converted, 1 some files failed, 2 usage error

Aspic is AGPL-3.0. A commercial licence for closed-source use: https://aspic.dev/commercial";

fn usage(msg: &str) -> ExitCode {
    eprintln!("error: {msg}\n\nrun `aspic --help` for usage");
    ExitCode::from(2)
}

struct Job {
    input: PathBuf,
    output: PathBuf,
}

fn collect_inputs(p: &Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        if let Ok(rd) = std::fs::read_dir(p) {
            let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            v.sort();
            for e in v {
                if e.is_dir() {
                    collect_inputs(&e, out);
                } else if e
                    .extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
                {
                    out.push(e);
                }
            }
        }
    } else {
        out.push(p.to_path_buf());
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("-h" | "--help" | "help") | None => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Some("-V" | "--version") => {
            println!("aspic {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("convert") => {}
        Some(other) => return usage(&format!("unknown command `{other}`")),
    }
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut output: Option<PathBuf> = None;
    let mut opts = aspic::Options::default();
    let mut report = false;
    let mut report_json: Option<String> = None;
    let mut quiet = false;
    let mut jobs = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        let mut val = || -> Option<String> {
            i += 1;
            args.get(i).cloned()
        };
        match a {
            "-o" | "--output" => match val() {
                Some(v) => output = Some(PathBuf::from(v)),
                None => return usage("--output needs a path"),
            },
            "--part" => match val()
                .and_then(|s| s.parse::<u8>().ok())
                .filter(|p| (1..=3).contains(p))
            {
                Some(p) => opts.part = p,
                None => return usage("--part must be 1, 2 or 3"),
            },
            "--level" => match val().map(|s| s.to_ascii_uppercase()) {
                Some(l) if l == "B" || l == "U" => opts.conformance = l.chars().next().unwrap(),
                _ => return usage("--level must be b or u"),
            },
            "--password" => opts.password = val().unwrap_or_default(),
            "--font-dir" => match val() {
                Some(d) => opts.font_dirs.push(PathBuf::from(d)),
                None => return usage("--font-dir needs a directory"),
            },
            "--no-system-fonts" => opts.system_fonts = false,
            "-j" | "--jobs" => match val()
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|&n| n > 0)
            {
                Some(n) => jobs = n,
                None => return usage("--jobs needs a number"),
            },
            "--report" => report = true,
            "--report-json" => report_json = val(),
            "-q" | "--quiet" => quiet = true,
            "--attach" => {
                let Some(spec) = val() else {
                    return usage("--attach needs a file");
                };
                let (path, rel) = match spec.rsplit_once(':') {
                    Some((p, r))
                        if ["Source", "Data", "Alternative", "Supplement", "Unspecified"]
                            .contains(&r) =>
                    {
                        (p.to_string(), r.to_string())
                    }
                    _ => (spec.clone(), "Unspecified".to_string()),
                };
                let Ok(data) = std::fs::read(&path) else {
                    return usage(&format!("cannot read {path}"));
                };
                let name = Path::new(&path)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or(path.clone());
                opts.attachments.push(aspic::attach::Attachment {
                    mime: aspic::attach::mime_for(&name).into(),
                    name,
                    data,
                    relationship: rel,
                    description: String::new(),
                });
                opts.part = 3;
            }
            "--facturx" | "--zugferd" | "--xrechnung" => {
                let Some(path) = val() else {
                    return usage("--facturx needs an XML file");
                };
                let Ok(data) = std::fs::read(&path) else {
                    return usage(&format!("cannot read {path}"));
                };
                let Some(level) = aspic::attach::facturx_level(&data) else {
                    return usage(&format!(
                        "{path} is not a Cross Industry Invoice (Factur-X / ZUGFeRD)"
                    ));
                };
                let name = if level == "XRECHNUNG" {
                    "xrechnung.xml"
                } else {
                    "factur-x.xml"
                }
                .to_string();
                let rel = if level == "MINIMUM" || level == "BASIC WL" {
                    "Data"
                } else {
                    "Alternative"
                };
                opts.attachments.push(aspic::attach::Attachment {
                    name: name.clone(),
                    data,
                    mime: "text/xml".into(),
                    relationship: rel.into(),
                    description: "Factur-X/ZUGFeRD invoice".into(),
                });
                opts.facturx = Some(aspic::attach::FacturX {
                    level,
                    file_name: name,
                });
                opts.part = 3;
            }
            s if s.starts_with('-') => return usage(&format!("unknown option `{s}`")),
            s => inputs.push(PathBuf::from(s)),
        }
        i += 1;
    }
    if opts.part == 1 && opts.conformance == 'U' {
        return usage("PDF/A-1 has levels b and a only; use --part 2 or 3 for level u");
    }
    if (!opts.attachments.is_empty()) && opts.part != 3 {
        return usage("attachments need --part 3");
    }
    let Some(output) = output else {
        return usage("missing --output");
    };
    if inputs.is_empty() {
        return usage("no input files");
    }
    let mut files = Vec::new();
    for p in &inputs {
        collect_inputs(p, &mut files);
    }
    let many = files.len() > 1 || inputs.iter().any(|p| p.is_dir());
    let mut work: Vec<Job> = Vec::new();
    if many {
        if output.exists() && !output.is_dir() {
            return usage("with several inputs, --output must be a directory");
        }
        if std::fs::create_dir_all(&output).is_err() {
            return usage(&format!("cannot create {}", output.display()));
        }
        // keep the folder structure below each input directory
        for f in &files {
            let base = inputs.iter().find(|p| p.is_dir() && f.starts_with(p));
            let rel = match base {
                Some(b) => f.strip_prefix(b).unwrap().to_path_buf(),
                None => PathBuf::from(f.file_name().unwrap()),
            };
            work.push(Job {
                input: f.clone(),
                output: output.join(rel),
            });
        }
    } else {
        work.push(Job {
            input: files[0].clone(),
            output: output.clone(),
        });
    }
    let opts = Arc::new(opts);
    let queue = Arc::new(Mutex::new(work.into_iter().rev().collect::<Vec<_>>()));
    let failed = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicUsize::new(0));
    let total = files.len();
    let single = !many;
    let threads: Vec<_> = (0..jobs.min(total))
        .map(|_| {
            let (queue, opts, failed, done) =
                (queue.clone(), opts.clone(), failed.clone(), done.clone());
            let report_json = report_json.clone();
            std::thread::spawn(move || {
                loop {
                    let Some(job) = queue.lock().unwrap().pop() else {
                        break;
                    };
                    let res = std::fs::read(&job.input)
                        .map_err(|e| e.to_string())
                        .and_then(|data| aspic::convert(&data, &opts).map_err(|e| e.to_string()));
                    let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                    match res {
                        Ok((pdf, rep)) => {
                            if let Some(parent) = job.output.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            if let Err(e) = std::fs::write(&job.output, pdf) {
                                eprintln!("error: {}: {e}", job.output.display());
                                failed.fetch_add(1, Ordering::SeqCst);
                                continue;
                            }
                            if single && let Some(p) = &report_json {
                                let _ = std::fs::write(p, rep.to_json());
                            }
                            if !quiet {
                                let subs = rep
                                    .fixes
                                    .iter()
                                    .filter(|(k, _)| k.contains("substitute"))
                                    .map(|(_, v)| v)
                                    .sum::<usize>();
                                let note = if subs > 0 {
                                    format!(" ({subs} missing fonts substituted)")
                                } else {
                                    String::new()
                                };
                                if single {
                                    println!(
                                        "{} -> {}: PDF/A-{}{}{}",
                                        job.input.display(),
                                        job.output.display(),
                                        opts.part,
                                        opts.conformance.to_ascii_lowercase(),
                                        note
                                    );
                                } else {
                                    println!("[{n}/{total}] {}{}", job.input.display(), note);
                                }
                            }
                            if report {
                                for (k, v) in &rep.fixes {
                                    println!("    {v:6}  {k}");
                                }
                                for w in &rep.warnings {
                                    println!("    warning: {w}");
                                }
                            }
                        }
                        Err(e) => {
                            eprintln!("error: {}: {e}", job.input.display());
                            failed.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                }
            })
        })
        .collect();
    for t in threads {
        let _ = t.join();
    }
    let f = failed.load(Ordering::SeqCst);
    if many && !quiet {
        println!("{} converted, {f} failed", total - f);
    }
    if f > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
