//! `5w report` — feedback about 5W itself, usually from the agents using it.
//!
//! A report is written locally first and sent only when someone says so: it can
//! carry task text, branch names and error messages from a private repository,
//! so nothing leaves the machine by default. 5W keeps its most recent failure,
//! and any crash, so the reporter does not have to reconstruct what happened.

use crate::bail;
use crate::git;
use crate::util::{Res, shell_word};
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const USAGE: &str = "\
usage: 5w report <what happened> [--expected <what you expected>] [--no-last]
       5w report list | show <n> | send <n> [--gh | --print] | rm <n>

  Saves a report about 5W itself — a refusal that looks wrong, a crash, a
  confusing message — under .git/5w/reports/. It attaches the last failure 5W
  recorded (command, message, version) unless --no-last. Nothing is sent.

  send opens a prefilled issue in a browser; --gh creates it with the gh CLI
  (at a terminal only);
  --print only prints the URL (what an agent without a browser should use).
  Read the report first: it may quote task text or branch names.

Issues go to https://github.com/mmmeon/5W unless FIVEW_ISSUES names another
owner/repo.";

const DEFAULT_REPO: &str = "mmmeon/5W";

pub fn dir() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let common = git::common_dir(&cwd).ok()?;
    Some(PathBuf::from(common).join("5w"))
}

/// Refuse a symlink in place of `d` or its reports directory: a report written,
/// read or removed through one lands wherever it points.
pub(crate) fn refuse_linked(d: &Path) -> Res<()> {
    crate::util::refuse_link(d)?;
    crate::util::refuse_link(&d.join("reports"))
}

/// The time since the epoch, and that second as text.
fn now() -> (Duration, String) {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = at.as_secs();
    // UTC, from the epoch, without a date library.
    let days = secs / 86400;
    let (h, m, s) = (secs % 86400 / 3600, secs % 3600 / 60, secs % 60);
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if mo <= 2 { 1 } else { 0 };
    (at, format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z"))
}

fn environment() -> String {
    let version = match option_env!("FIVEW_COMMIT") {
        Some(c) => format!("{} ({c})", env!("CARGO_PKG_VERSION")),
        None => env!("CARGO_PKG_VERSION").to_string(),
    };
    let gitv = git::version();
    let who = if std::env::var_os("FIVEW_AGENT").is_some() || !std::io::stdin().is_terminal() {
        "non-interactive (likely an agent)"
    } else {
        "interactive"
    };
    format!(
        "- 5w {version}\n- {} {}\n- {gitv}\n- session: {who}\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

/// Record a failure for a later report. Best effort: never fails the command.
pub fn record_failure(args: &[String], message: &str) {
    let Some(d) = dir() else { return };
    if refuse_linked(&d).is_err() || fs::create_dir_all(&d).is_err() {
        return;
    }
    let (_, stamp) = now();
    // Each argument on the line, so none of it can end the block it stands in.
    let quoted: Vec<String> = args.iter().map(|a| shell_word(a)).collect();
    let body = format!(
        "When: {stamp}\n\nCommand:\n\n```\n5w {}\n```\n\nMessage:\n\n```\n{}\n```\n",
        quoted.join(" "),
        message.trim_end()
    );
    let _ = crate::util::write_file(&d.join("last-failure.md"), body);
}

/// Install a panic hook that records the crash and says how to report it.
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let args: Vec<String> = std::env::args().skip(1).collect();
        record_failure(&args, &format!("panic: {info}"));
        default(info);
        eprintln!(
            "5w crashed — this is a bug. `5w report \"<what you were doing>\"` saves it with the crash attached."
        );
    }));
}

pub fn reports(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(d.join("reports"))
        .map(|rd| {
            rd.flatten()
                // Only files: a symlink here would show or send what it points at.
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "md"))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn pick(d: &Path, n: Option<&String>) -> Res<PathBuf> {
    let all = reports(d);
    let n: usize = n
        .ok_or("which report? `5w report list`")?
        .trim_start_matches('#')
        .parse()
        .map_err(|_| "a report number, from `5w report list`".to_string())?;
    all.get(n.wrapping_sub(1))
        .cloned()
        .ok_or_else(|| format!("no report {n}"))
}

pub fn title_of(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or("")
        .trim_start_matches("# ")
        .to_string()
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn run(args: &[String]) -> Res<()> {
    let Some(d) = dir() else {
        bail!("5w report keeps reports in the repository's .git — run it inside one")
    };
    refuse_linked(&d)?;
    let sub = args.first().map(|s| s.as_str());
    if let Some(cmd @ ("list" | "ls" | "show" | "rm" | "send")) = sub {
        let rest = &args[1..];
        // `send` takes `--gh` or `--print` after the number; nothing else takes a flag.
        let takes: &[&str] = if cmd == "send" {
            &["--gh", "--print"]
        } else {
            &[]
        };
        if let Some(f) = rest
            .iter()
            .find(|a| a.starts_with("--") && !takes.contains(&a.as_str()))
        {
            bail!("unknown flag {f} for report {cmd} (5w report {cmd} --help)");
        }
    }
    match sub {
        None => {
            print!("{USAGE}\n");
            Ok(())
        }
        Some("list" | "ls") => {
            let all = reports(&d);
            if all.is_empty() {
                println!("(no reports)");
            }
            for (i, p) in all.iter().enumerate() {
                let text = crate::util::read_nofollow(p).unwrap_or_default();
                let sent = if text.contains("\nSent: ") {
                    " (sent)"
                } else {
                    ""
                };
                println!("{} {}{sent}", i + 1, title_of(&text));
            }
            Ok(())
        }
        Some("show") => {
            print!(
                "{}",
                crate::util::read_nofollow(&pick(&d, args.get(1))?).map_err(|e| e.to_string())?
            );
            Ok(())
        }
        Some("rm") => {
            let p = pick(&d, args.get(1))?;
            fs::remove_file(&p).map_err(|e| e.to_string())?;
            println!("removed {}", p.display());
            Ok(())
        }
        Some("send") => send(&d, &args[1..]),
        Some(_) => create(&d, args),
    }
}

/// A report's file, named to sort by time and never collide: two agents can report in
/// one second. All from one reading of the clock: the nanoseconds of a later one, past
/// the turn of the second, sort before a report already saved in it.
fn file_name(at: Duration, k: u32) -> String {
    let again = match k {
        0 => String::new(),
        k => format!("-{k}"),
    };
    format!("{}-{:09}{again}.md", at.as_secs(), at.subsec_nanos())
}

fn create(d: &Path, args: &[String]) -> Res<()> {
    let mut what = Vec::new();
    let mut expected = None;
    let mut attach_last = true;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--expected" => {
                expected = Some(args.get(i + 1).ok_or("--expected needs text")?.clone());
                i += 1;
            }
            "--no-last" => attach_last = false,
            a => what.push(a.to_string()),
        }
        i += 1;
    }
    let what = what.join(" ");
    if what.trim().is_empty() {
        bail!("say what happened: 5w report \"<what happened>\"");
    }
    let (at, stamp) = now();
    let title = crate::util::truncate(what.lines().next().unwrap_or(""), 80);
    let mut body = format!("# {title}\n\n## What happened\n\n{what}\n");
    if let Some(e) = &expected {
        body += &format!("\n## Expected\n\n{e}\n");
    }
    let last = d.join("last-failure.md");
    // Never through a symlink: the record would quote what it points at.
    if attach_last && let Ok(l) = crate::util::read_nofollow(&last) {
        body += &format!("\n## Last failure 5w recorded\n\n{l}");
    }
    body += &format!("\n## Environment\n\n{}- reported: {stamp}\n", environment());
    let rdir = d.join("reports");
    fs::create_dir_all(&rdir).map_err(|e| e.to_string())?;
    let mut path = rdir.join(file_name(at, 0));
    let mut k = 1;
    while path.exists() {
        path = rdir.join(file_name(at, k));
        k += 1;
    }
    {
        use std::io::Write;
        crate::util::write_options()
            .create_new(true)
            .open(&path)
            .and_then(|mut f| f.write_all(body.as_bytes()))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    let n = reports(d)
        .iter()
        .position(|p| *p == path)
        .map(|i| i + 1)
        .unwrap_or(0);
    println!("saved report {n}: {}", path.display());
    println!(
        "nothing was sent. Read it (`5w report show {n}`) — it may quote task text — then `5w report send {n}`."
    );
    Ok(())
}

fn send(d: &Path, args: &[String]) -> Res<()> {
    let path = pick(d, args.first())?;
    let text = crate::util::read_nofollow(&path).map_err(|e| e.to_string())?;
    let repo = std::env::var("FIVEW_ISSUES").unwrap_or_else(|_| DEFAULT_REPO.to_string());
    let title = title_of(&text);
    let body = text
        .split_once('\n')
        .map(|(_, b)| b.trim_start())
        .unwrap_or("");
    let mode = args.get(1).map(|s| s.as_str());
    let url = format!(
        "https://github.com/{repo}/issues/new?labels=report&title={}&body={}",
        url_encode(&title),
        url_encode(body)
    );
    // `gh` posts with the owner's credentials: only for a person at a terminal,
    // never for a caller piping 5w's output (an agent let out of its sandbox
    // for this command). The browser files nothing until a person submits it.
    let person = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let sent = match mode {
        Some("--gh") if !person => bail!(
            "--gh posts with your gh login and needs a terminal; `5w report send {} --print` prints the issue URL to open",
            args[0]
        ),
        Some("--gh") => {
            let o = Command::new("gh")
                .args([
                    "issue", "create", "--repo", &repo, "--title", &title, "--body", body,
                ])
                .output()
                .map_err(|e| format!("cannot run gh: {e}"))?;
            if !o.status.success() {
                bail!(
                    "gh issue create failed: {}",
                    crate::util::one_line(&String::from_utf8_lossy(&o.stderr))
                );
            }
            let link = String::from_utf8_lossy(&o.stdout).trim().to_string();
            println!("created {link}");
            link
        }
        Some("--print") => {
            println!("{url}");
            return Ok(());
        }
        None => {
            let opener = if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            };
            let opened = std::io::stdout().is_terminal()
                && Command::new(opener)
                    .arg(&url)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            if !opened {
                println!("{url}");
                match person {
                    true => println!(
                        "(open that URL to file the issue; or `5w report send {} --gh`)",
                        args[0]
                    ),
                    false => println!("(open that URL to file the issue)"),
                }
                return Ok(());
            }
            println!("opened a prefilled issue for {repo} — submit it in the browser");
            url
        }
        Some(m) => bail!("unknown send mode {m} (--gh or --print)"),
    };
    let (_, stamp) = now();
    let _ = crate::util::write_file(&path, format!("{text}\nSent: {stamp} {sent}\n"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #262: names sort as their times do, over the turn of a second too.
    #[test]
    fn report_files_sort_by_time() {
        let name = |s, n| file_name(Duration::new(s, n), 0);
        let v = [
            name(1_799_999_999, 999_999_999),
            name(1_800_000_000, 0),
            name(1_800_000_000, 7),
            name(1_800_000_000, 100_000_000),
        ];
        assert_eq!(v[2], "1800000000-000000007.md");
        assert!(v.is_sorted(), "{v:?}");
    }
}
