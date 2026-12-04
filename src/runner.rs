use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Stdio;
pub use std::time::Duration;
use std::time::Instant;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::config::Config;

const LIMIT: [&str; 9] = [
    "usage limit",
    "rate limit",
    "rate_limit",
    "quota",
    "too many requests",
    "limit reached",
    "resource_exhausted",
    "overloaded",
    "hit your limit",
];
const AUTH: [&str; 10] = [
    "not logged in",
    "please sign in",
    "sign in to",
    "authentication required",
    "login required",
    "unauthorized",
    "please log in",
    "run /login",
    "invalid api key",
    "no credentials",
];
/// Jeda antara SIGTERM dan SIGKILL saat waktu habis.
const GRACE: Duration = Duration::from_secs(3);

pub type Env = Vec<(String, String)>;

#[derive(Debug, Clone)]
pub struct Output {
    pub code: i32,
    pub out: String,
    pub err: String,
    pub timed_out: bool,
    pub seconds: f64,
}

impl Output {
    #[must_use]
    pub fn text(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }
}

/// Env proses saat ini tanpa variabel rahasia dari `[env]`, ditambah penanda run tim-ai.
#[must_use]
pub fn clean_env(cfg: &Config) -> Env {
    let mut env: Env = std::env::vars()
        .filter(|(k, _)| {
            !cfg.env.remove.contains(k) && !cfg.env.remove_prefixes.iter().any(|p| k.starts_with(p.as_str()))
        })
        .collect();
    env.retain(|(k, _)| k != "TIM_AI_RUN" && k != "PYTHONDONTWRITEBYTECODE");
    env.push(("TIM_AI_RUN".into(), "1".into()));
    env.push(("PYTHONDONTWRITEBYTECODE".into(), "1".into()));
    env
}

async fn read_all(pipe: Option<impl AsyncRead + Unpin>) -> String {
    let mut buf = Vec::new();
    if let Some(mut p) = pipe {
        let _ = p.read_to_end(&mut buf).await;
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn signal_group(pid: Option<u32>, sig: Signal) {
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) {
        let _ = killpg(Pid::from_raw(pid), sig);
    }
}

/// Jalankan perintah di grup proses sendiri. Waktu habis: SIGTERM ke seluruh grup, lalu SIGKILL.
pub async fn run(argv: &[String], cwd: &Path, env: &Env, timeout: Duration, stdin: Option<&str>) -> Output {
    let start = Instant::now();
    let Some((prog, rest)) = argv.split_first() else {
        return Output {
            code: 127,
            out: String::new(),
            err: "perintah kosong".into(),
            timed_out: false,
            seconds: 0.0,
        };
    };
    let spawned = Command::new(prog)
        .args(rest)
        .current_dir(cwd)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .process_group(0)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Output {
                code: 127,
                out: String::new(),
                err: format!("perintah tidak ditemukan: {prog}"),
                timed_out: false,
                seconds: 0.0,
            };
        }
        Err(e) => {
            return Output {
                code: 126,
                out: String::new(),
                err: format!("{prog}: {e}"),
                timed_out: false,
                seconds: 0.0,
            };
        }
    };
    let pid = child.id();
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let text = text.to_owned();
        tokio::spawn(async move {
            let _ = pipe.write_all(text.as_bytes()).await;
        });
    }
    let mut out = tokio::spawn(read_all(child.stdout.take()));
    let mut err = tokio::spawn(read_all(child.stderr.take()));
    // Batas waktu mencakup pembacaan pipa: job latar yang memegang stdout tidak boleh menahan run selamanya.
    let finished = tokio::time::timeout(timeout, async {
        let status = child.wait().await.ok();
        let o = (&mut out).await.unwrap_or_default();
        let e = (&mut err).await.unwrap_or_default();
        (status, o, e)
    })
    .await;
    let (status, out, err, timed_out) = if let Ok((status, o, e)) = finished {
        (status, o, e, false)
    } else {
        signal_group(pid, Signal::SIGTERM);
        let status = tokio::time::timeout(GRACE, child.wait())
            .await
            .ok()
            .and_then(Result::ok);
        // Cucu proses yang mengabaikan SIGTERM tetap dihentikan.
        signal_group(pid, Signal::SIGKILL);
        let status = if status.is_some() {
            status
        } else {
            child.wait().await.ok()
        };
        let o = tokio::time::timeout(GRACE, &mut out)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let e = tokio::time::timeout(GRACE, &mut err)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        (status, o, e, true)
    };
    let code = status.map_or(-1, |s| s.code().unwrap_or_else(|| -s.signal().unwrap_or(0)));
    Output {
        code,
        out,
        err,
        timed_out,
        seconds: (start.elapsed().as_secs_f64() * 10.0).round() / 10.0,
    }
}

/// Prefix Bubblewrap yang sudah terbukti jalan di mesin ini, atau kosong.
pub async fn mount_sandbox() -> Vec<String> {
    let Some(bwrap) = which("bwrap") else { return Vec::new() };
    let prefix: Vec<String> = [
        bwrap.as_str(),
        "--die-with-parent",
        "--unshare-pid",
        "--bind",
        "/",
        "/",
        "--proc",
        "/proc",
    ]
    .map(String::from)
    .to_vec();
    let truth = which("true").unwrap_or_else(|| "/usr/bin/true".into());
    let mut probe = prefix.clone();
    probe.extend(["--".into(), truth]);
    let env: Env = std::env::vars().collect();
    if run(&probe, Path::new("/"), &env, Duration::from_secs(5), None)
        .await
        .code
        == 0
    {
        prefix
    } else {
        Vec::new()
    }
}

/// Path lengkap sebuah program di `PATH`.
#[must_use]
pub fn which(prog: &str) -> Option<String> {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(prog))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

#[must_use]
pub fn kind_of(text: &str) -> &'static str {
    let low = text.to_lowercase();
    if AUTH.iter().any(|w| low.contains(w)) {
        "auth"
    } else if LIMIT.iter().any(|w| low.contains(w)) {
        "limit"
    } else {
        "error"
    }
}

#[must_use]
pub fn classify(o: &Output) -> &'static str {
    if o.timed_out {
        "timeout"
    } else if o.code == 127 {
        "missing"
    } else if o.code != 0 {
        kind_of(&o.text())
    } else {
        "ok"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    #[tokio::test]
    async fn runs_with_stdin_and_env() {
        let env = vec![
            ("PATH".into(), std::env::var("PATH").unwrap()),
            ("X_UJI".into(), "ya".into()),
        ];
        let o = run(
            &argv(&["sh", "-c", "cat; printf \" $X_UJI\""]),
            Path::new("/"),
            &env,
            Duration::from_secs(5),
            Some("halo"),
        )
        .await;
        assert_eq!((o.code, o.out.as_str(), o.timed_out), (0, "halo ya", false));
        assert_eq!(classify(&o), "ok");
    }

    #[tokio::test]
    async fn missing_command_is_127() {
        let o = run(
            &argv(&["tidak-ada-perintah-ini"]),
            Path::new("/"),
            &Vec::new(),
            Duration::from_secs(5),
            None,
        )
        .await;
        assert_eq!(o.code, 127);
        assert_eq!(o.err, "perintah tidak ditemukan: tidak-ada-perintah-ini");
        assert_eq!(classify(&o), "missing");
    }

    #[tokio::test]
    async fn timeout_kills_the_whole_group() {
        let env = vec![("PATH".into(), std::env::var("PATH").unwrap())];
        let start = std::time::Instant::now();
        let o = run(
            &argv(&["sh", "-c", "sleep 30 & sleep 30"]),
            Path::new("/"),
            &env,
            Duration::from_secs(1),
            None,
        )
        .await;
        assert!(o.timed_out);
        assert!(start.elapsed() < Duration::from_secs(8), "{:?}", start.elapsed());
        assert_eq!(classify(&o), "timeout");
    }

    #[tokio::test]
    async fn background_job_holding_pipe_does_not_hang() {
        let env = vec![("PATH".into(), std::env::var("PATH").unwrap())];
        let start = std::time::Instant::now();
        let o = run(
            &argv(&["sh", "-c", "sleep 30 & echo hi"]),
            Path::new("/"),
            &env,
            Duration::from_secs(1),
            None,
        )
        .await;
        assert!(start.elapsed() < Duration::from_secs(8), "{:?}", start.elapsed());
        assert!(o.timed_out);
    }

    #[test]
    fn classify_limit_and_auth() {
        let o = |err: &str| Output {
            code: 1,
            out: String::new(),
            err: err.into(),
            timed_out: false,
            seconds: 0.0,
        };
        assert_eq!(classify(&o("You've hit your usage limit")), "limit");
        assert_eq!(classify(&o("Not logged in. Please run /login")), "auth");
        assert_eq!(classify(&o("boom")), "error");
    }

    #[test]
    fn clean_env_drops_secrets() {
        let mut cfg = crate::config::load(&crate::paths::home().join("config.toml")).unwrap();
        cfg.env.remove = vec!["PATH".into()];
        cfg.env.remove_prefixes = vec!["HOM".into()];
        let env = clean_env(&cfg);
        assert!(!env.iter().any(|(k, _)| k == "PATH" || k.starts_with("HOM")));
        assert!(env.contains(&("TIM_AI_RUN".into(), "1".into())));
        assert!(env.contains(&("PYTHONDONTWRITEBYTECODE".into(), "1".into())));
    }
}
