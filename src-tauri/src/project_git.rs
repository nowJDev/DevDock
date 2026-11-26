// 등록된 프로젝트의 로컬 Git 상태와 원격 브랜치의 최신 커밋을 읽는다.
use chrono::Utc;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const LOCAL_TIMEOUT: Duration = Duration::from_secs(4);
const REMOTE_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_OUTPUT: usize = 64 * 1024;
const CHECK_FAILED: &str = "로컬 Git 상태를 확인할 수 없습니다.";

fn checked_at() -> String {
    Utc::now().to_rfc3339()
}

pub(crate) fn unavailable(detail: &str) -> Value {
    json!({"state":"unavailable", "checkedAt":checked_at(), "detail":detail})
}

fn locate_git() -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let filename = if cfg!(windows) { "git.exe" } else { "git" };
    std::env::split_paths(&paths)
        .filter(|path| path.is_absolute())
        .map(|path| path.join(filename))
        .find(|path| path.is_file())
}

fn output(
    git: &Path,
    root: &Path,
    config: &[String],
    arguments: &[&str],
    deadline: Instant,
) -> io::Result<(bool, Vec<u8>)> {
    if Instant::now() >= deadline {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let mut command = Command::new(git);
    command
        .current_dir(root)
        .args([
            "--no-pager",
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.askPass=",
            "-c",
            "credential.helper=",
        ])
        .args(config)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "Never")
        .env("GIT_ALLOW_PROTOCOL", "http:https:ssh:file")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -oBatchMode=yes -oStrictHostKeyChecking=yes",
        )
        .env("GIT_SSH_VARIANT", "ssh")
        .env("SSH_ASKPASS_REQUIRE", "never");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let (mut child, _owner) = crate::child_process::spawn(&mut command)?;
    let mut stdout = child.stdout.take().expect("piped Git stdout");
    let reader = thread::spawn(move || {
        let mut buffer = Vec::new();
        (&mut stdout)
            .take(MAX_OUTPUT as u64)
            .read_to_end(&mut buffer)?;
        io::copy(&mut stdout, &mut io::sink())?;
        Ok::<_, io::Error>(buffer)
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                #[cfg(windows)]
                drop(_owner);
                let bytes = reader.join().map_err(|_| io::ErrorKind::Other)??;
                return Ok((status.success(), bytes));
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
            pending => {
                let _ = child.kill();
                let _ = child.wait();
                #[cfg(windows)]
                drop(_owner);
                return Err(pending
                    .err()
                    .unwrap_or_else(|| io::ErrorKind::TimedOut.into()));
            }
        }
    }
}

fn without_external_filters(git: &Path, root: &Path, deadline: Instant) -> Option<Vec<String>> {
    let (_, keys) = output(
        git,
        root,
        &[],
        &[
            "config",
            "--null",
            "--name-only",
            "--get-regexp",
            r"^filter\..*\.(clean|process|required)$",
        ],
        deadline,
    )
    .ok()?;
    if keys.len() == MAX_OUTPUT || (!keys.is_empty() && !keys.ends_with(b"\0")) {
        return None;
    }
    let mut settings = Vec::new();
    for key in std::str::from_utf8(&keys).ok()?.split_terminator('\0') {
        if key.contains('=') || key.chars().any(char::is_control) {
            return None;
        }
        settings.push("-c".to_owned());
        settings.push(if key.ends_with(".required") {
            format!("{key}=false")
        } else {
            format!("{key}=")
        });
    }
    Some(settings)
}

fn digest(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn local(git: &Path, root: &Path, deadline: Instant) -> Option<Value> {
    let (ok, top_level) =
        output(git, root, &[], &["rev-parse", "--show-toplevel"], deadline).ok()?;
    let top_level = std::str::from_utf8(&top_level)
        .ok()?
        .trim_end_matches(['\r', '\n']);
    if !ok || std::fs::canonicalize(top_level).ok()? != root {
        return None;
    }
    let config = without_external_filters(git, root, deadline)?;
    let (ok, bytes) = output(
        git,
        root,
        &config,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=normal",
            "--ignore-submodules=dirty",
        ],
        deadline,
    )
    .ok()?;
    if !ok {
        return None;
    }
    let mut result = json!({"state":"ready", "checkedAt":checked_at(), "dirty":false});
    for field in bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
    {
        let Some(header) = field.strip_prefix(b"# ") else {
            result["dirty"] = json!(true);
            break;
        };
        let header = std::str::from_utf8(header).ok()?;
        if let Some(sha) = header.strip_prefix("branch.oid ").filter(|sha| digest(sha)) {
            result["head"] = json!(sha);
        } else if let Some(branch) = header
            .strip_prefix("branch.head ")
            .filter(|name| *name != "(detached)")
        {
            result["branch"] = json!(branch);
        } else if let Some(upstream) = header.strip_prefix("branch.upstream ") {
            result["upstream"] = json!(upstream);
        }
    }
    Some(result)
}

struct RemoteTarget {
    display: String,
    name: String,
    reference: String,
    identity: String,
}

fn target_identity(
    git: &Path,
    root: &Path,
    remote: &str,
    reference: &str,
    deadline: Instant,
) -> Option<String> {
    let (ok, url) = output(
        git,
        root,
        &[],
        &["remote", "get-url", "--", remote],
        deadline,
    )
    .ok()?;
    let url = std::str::from_utf8(&url)
        .ok()?
        .trim_end_matches(['\r', '\n']);
    if !ok || url.is_empty() || url.chars().any(char::is_control) {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(url);
    hash.update([0]);
    hash.update(reference);
    Some(format!("{:x}", hash.finalize()))
}

fn upstream_target(
    git: &Path,
    root: &Path,
    branch: &str,
    deadline: Instant,
) -> Result<Option<RemoteTarget>, ()> {
    let branch_ref = format!("refs/heads/{branch}");
    let (ok, refs) = output(
        git,
        root,
        &[],
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(refname)%00%(upstream:short)%00%(upstream:remotename)%00%(upstream:remoteref)",
            "--",
            &branch_ref,
        ],
        deadline,
    )
    .map_err(|_| ())?;
    if !ok {
        return Err(());
    }
    if refs.is_empty() {
        return Ok(None);
    }
    let fields = std::str::from_utf8(&refs).map_err(|_| ())?.trim_end();
    let (found_branch, fields) = fields.split_once('\0').ok_or(())?;
    if found_branch != branch_ref {
        return Ok(None);
    }
    let (display, rest) = fields.split_once('\0').ok_or(())?;
    let (remote, reference) = rest.split_once('\0').ok_or(())?;
    if display.is_empty()
        || remote.is_empty()
        || remote == "."
        || !reference.starts_with("refs/heads/")
    {
        return Ok(None);
    }
    let identity = target_identity(git, root, remote, reference, deadline).ok_or(())?;
    Ok(Some(RemoteTarget {
        display: display.to_owned(),
        name: remote.to_owned(),
        reference: reference.to_owned(),
        identity,
    }))
}

fn remote_head(git: &Path, root: &Path, target: &RemoteTarget) -> Option<String> {
    let deadline = Instant::now() + REMOTE_TIMEOUT;
    let config = if cfg!(windows) {
        vec!["-c".to_owned(), "credential.helper=manager".to_owned()]
    } else {
        Vec::new()
    };
    let (ok, matched) = output(
        git,
        root,
        &config,
        &[
            "ls-remote",
            "--exit-code",
            "--refs",
            "--upload-pack=git-upload-pack",
            "--",
            &target.name,
            &target.reference,
        ],
        deadline,
    )
    .ok()?;
    if !ok
        || target_identity(git, root, &target.name, &target.reference, deadline).as_deref()
            != Some(target.identity.as_str())
    {
        return None;
    }
    std::str::from_utf8(&matched)
        .ok()?
        .lines()
        .find_map(|line| {
            let (sha, found) = line.split_once('\t')?;
            (found == target.reference && digest(sha)).then(|| sha.to_owned())
        })
}

pub(crate) fn inspect(root: &Path, remote: bool) -> Value {
    let Some(git) = locate_git() else {
        return unavailable("Git을 찾을 수 없습니다.");
    };
    let Ok(root) = std::fs::canonicalize(root) else {
        return unavailable("등록된 Git 작업 폴더를 확인할 수 없습니다.");
    };
    if !root.join(".git").exists() {
        return unavailable("등록된 작업 폴더에 Git 저장소가 없습니다.");
    }
    let deadline = Instant::now() + LOCAL_TIMEOUT;
    let Some(mut result) = local(&git, &root, deadline) else {
        return unavailable(CHECK_FAILED);
    };
    let use_main = result["upstream"].is_null() && result["branch"].as_str() != Some("main");
    let target = match (result["branch"].as_str(), result["upstream"].as_str()) {
        (Some(branch), Some(_)) => upstream_target(&git, &root, branch, deadline),
        _ if use_main => upstream_target(&git, &root, "main", deadline),
        _ => Ok(None),
    };
    if let Ok(Some(target)) = &target {
        result["upstreamIdentity"] = json!(target.identity);
        if use_main {
            result["remoteBase"] = json!(target.display);
        }
    }
    if remote {
        let reference = result["upstream"]
            .as_str()
            .or_else(|| result["remoteBase"].as_str());
        let head = match target {
            Ok(Some(target)) => remote_head(&git, &root, &target).map(Some).ok_or(()),
            Ok(None) => Ok(None),
            Err(()) => Err(()),
        };
        result["remote"] = match head {
            Ok(Some(head)) => {
                json!({"state":"ok", "ref":reference, "head":head, "checkedAt":checked_at()})
            }
            Ok(None) => json!({"state":"unconfigured", "checkedAt":checked_at()}),
            Err(()) => json!({
                "state":"failed", "ref":reference, "checkedAt":checked_at(),
                "detail":"원격 Git 조회에 실패했습니다. 연결과 인증을 확인해 주세요."
            }),
        };
    }
    result
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        path::Path,
        process::Command,
        thread,
        time::{Duration, Instant},
    };

    fn git(root: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit(root: &Path, message: &str) -> String {
        git(
            root,
            &[
                "-c",
                "user.name=DevDock",
                "-c",
                "user.email=test@example.test",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-m",
                message,
            ],
        );
        git(root, &["rev-parse", "HEAD"])
    }

    #[test]
    fn reads_the_configured_http_remote() {
        let local = tempfile::tempdir().unwrap();
        git(local.path(), &["init", "-b", "main"]);
        let head = commit(local.path(), "initial");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/repo.git", listener.local_addr().unwrap());
        git(local.path(), &["remote", "add", "origin", &url]);
        git(
            local.path(),
            &["update-ref", "refs/remotes/origin/main", &head],
        );
        git(
            local.path(),
            &["branch", "--set-upstream-to", "origin/main"],
        );
        let advertised = format!("{head}\trefs/heads/main\n");
        let server = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(1)))
                    .unwrap();
                let mut request = String::new();
                let mut reader = BufReader::new(&stream);
                reader.read_line(&mut request).unwrap();
                let mut header = String::new();
                loop {
                    header.clear();
                    if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                        break;
                    }
                }
                let body = if request.contains("/info/refs") {
                    &advertised
                } else {
                    "ref: refs/heads/main\n"
                };
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                if request.contains("/HEAD ") {
                    break;
                }
            }
        });
        let checked = super::inspect(local.path(), true);
        server.join().unwrap();
        assert_eq!(checked["remote"]["state"], "ok", "{checked}");
        assert_eq!(checked["remote"]["head"], head);
    }

    #[test]
    fn reads_live_upstream_without_updating_tracking_ref() {
        let local = tempfile::tempdir().unwrap();
        let remote = tempfile::tempdir().unwrap();
        git(local.path(), &["init", "-b", "main"]);
        git(remote.path(), &["init", "--bare"]);
        let previous = commit(local.path(), "previous");
        git(
            local.path(),
            &["remote", "add", "origin", remote.path().to_str().unwrap()],
        );
        git(local.path(), &["push", "--set-upstream", "origin", "main"]);
        let latest = commit(local.path(), "latest");
        git(local.path(), &["push", "origin", "main"]);
        git(
            local.path(),
            &["update-ref", "refs/remotes/origin/main", &previous],
        );
        fs::write(local.path().join("바뀐 파일.txt"), "test").unwrap();
        let index = fs::read(local.path().join(".git/index")).ok();

        let local_only = super::inspect(local.path(), false);
        assert_eq!(local_only["branch"], "main");
        assert_eq!(local_only["head"], latest);
        assert_eq!(local_only["dirty"], true);
        assert_eq!(local_only["upstream"], "origin/main");
        assert!(local_only.get("remote").is_none());

        let checked = super::inspect(local.path(), true);
        assert_eq!(checked["remote"]["state"], "ok");
        assert_eq!(checked["remote"]["ref"], "origin/main");
        assert_eq!(checked["remote"]["head"], latest);
        let identity = checked["upstreamIdentity"].as_str().unwrap();
        assert_eq!(identity.len(), 64);
        assert_eq!(local_only["upstreamIdentity"], identity);
        assert!(!checked
            .to_string()
            .contains(remote.path().to_str().unwrap()));
        assert_eq!(git(local.path(), &["rev-parse", "origin/main"]), previous);
        assert_eq!(fs::read(local.path().join(".git/index")).ok(), index);

        git(
            local.path(),
            &["update-ref", "-d", "refs/remotes/origin/main"],
        );
        let no_tracking_ref = super::inspect(local.path(), true);
        assert_eq!(no_tracking_ref["upstream"], "origin/main");
        assert_eq!(no_tracking_ref["remote"]["head"], latest);

        git(
            local.path(),
            &["remote", "set-url", "origin", "ext::unsupported-helper"],
        );
        let changed_url = super::inspect(local.path(), false);
        assert_eq!(changed_url["upstream"], "origin/main");
        assert_ne!(changed_url["upstreamIdentity"], identity);
        let failed = super::inspect(local.path(), true);
        assert_eq!(failed["remote"]["state"], "failed");
        assert!(!failed.to_string().contains("unsupported-helper"));
    }

    #[test]
    fn reports_changes_without_running_repository_clean_filters() {
        let local = tempfile::tempdir().unwrap();
        git(local.path(), &["init", "-b", "main"]);
        fs::write(
            local.path().join(".gitattributes"),
            "sample.txt filter=guard\n",
        )
        .unwrap();
        fs::write(local.path().join("sample.txt"), "original").unwrap();
        git(local.path(), &["add", "."]);
        commit(local.path(), "initial");
        git(
            local.path(),
            &[
                "config",
                "filter.guard.clean",
                "git config --local devdock.helper-ran yes",
            ],
        );
        fs::write(local.path().join("sample.txt"), "updated content").unwrap();

        let checked = super::inspect(local.path(), true);
        assert_eq!(checked["dirty"], true);
        assert_eq!(checked["remote"]["state"], "unconfigured");
        let config = fs::read_to_string(local.path().join(".git/config")).unwrap();
        assert!(!config.contains("helper-ran = yes"));
    }

    #[test]
    fn compares_a_local_work_branch_with_mains_configured_remote() {
        let local = tempfile::tempdir().unwrap();
        let remote = tempfile::tempdir().unwrap();
        git(local.path(), &["init", "-b", "main"]);
        git(remote.path(), &["init", "--bare"]);
        let remote_head = commit(local.path(), "integration baseline");
        git(
            local.path(),
            &["remote", "add", "origin", remote.path().to_str().unwrap()],
        );
        git(local.path(), &["push", "--set-upstream", "origin", "main"]);
        git(local.path(), &["switch", "-c", "feature/local-work"]);
        let feature_head = commit(local.path(), "work in progress");

        let local_only = super::inspect(local.path(), false);
        let refreshed = super::inspect(local.path(), true);
        assert_eq!(local_only["branch"], "feature/local-work");
        assert_eq!(local_only["head"], feature_head);
        assert!(local_only.get("upstream").is_none());
        assert_eq!(local_only["remoteBase"], "origin/main");
        assert!(local_only.get("remote").is_none());
        assert_eq!(refreshed["remote"]["state"], "ok");
        assert_eq!(refreshed["remote"]["ref"], "origin/main");
        assert_eq!(refreshed["remote"]["head"], remote_head);
        assert_eq!(
            refreshed["upstreamIdentity"],
            local_only["upstreamIdentity"]
        );
        assert_eq!(
            git(
                local.path(),
                &[
                    "for-each-ref",
                    "--format=%(upstream:short)",
                    "refs/heads/feature/local-work"
                ]
            ),
            ""
        );

        git(local.path(), &["branch", "-m", "main", "integration"]);
        git(local.path(), &["branch", "-m", "integration", "main/old"]);
        let no_main = super::inspect(local.path(), true);
        assert!(no_main.get("remoteBase").is_none());
        assert_eq!(no_main["remote"]["state"], "unconfigured");
    }

    #[test]
    fn distinguishes_non_repository_from_missing_remote() {
        let root = tempfile::tempdir().unwrap();
        let missing = super::inspect(root.path(), true);
        assert_eq!(missing["state"], "unavailable");
        assert_eq!(
            missing["detail"],
            "등록된 작업 폴더에 Git 저장소가 없습니다."
        );

        git(root.path(), &["init", "-b", "main"]);
        let unborn = super::inspect(root.path(), true);
        assert_eq!(unborn["state"], "ready");
        assert_eq!(unborn["branch"], "main");
        assert!(unborn.get("head").is_none());
        assert_eq!(unborn["remote"]["state"], "unconfigured");

        commit(root.path(), "initial");
        git(root.path(), &["switch", "-c", "local-copy"]);
        git(root.path(), &["branch", "--set-upstream-to", "main"]);
        let local_tracking = super::inspect(root.path(), true);
        assert_eq!(local_tracking["upstream"], "main");
        assert_eq!(local_tracking["remote"]["state"], "unconfigured");
    }
}
