// 등록된 프로젝트의 재개 문서와 확인된 마감 정보를 읽는다.
use super::{
    err, publish_files::is_unc, report_picker::is_link, scanner::relative_path, KnowledgeService,
    Result,
};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};

fn document_text(path: &Path, limit: u64) -> Option<String> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || is_link(&metadata) || metadata.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > limit {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn previous_remote(path: &Path, body: &str) -> Option<Value> {
    let parent = path.parent()?;
    let mut confirmed = None;
    for line in body.lines().filter(|line| line.contains("origin/main")) {
        for link in line.split("](").skip(1) {
            let Some((name, _)) = link.split_once(')') else {
                continue;
            };
            if !name.ends_with("-push.json")
                || name.contains(['/', '\\'])
                || name.chars().any(char::is_control)
                || relative_path(name).is_err()
            {
                continue;
            }
            let Some(receipt) = document_text(&parent.join(name), 64 * 1024).and_then(|text| {
                serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok()
            }) else {
                continue;
            };
            let Some(head) = receipt["remoteMain"].as_str().filter(|head| {
                matches!(head.len(), 40 | 64)
                    && head.bytes().all(|c| c.is_ascii_hexdigit())
                    && line
                        .split(|c: char| !c.is_ascii_hexdigit())
                        .any(|word| word.eq_ignore_ascii_case(head))
            }) else {
                continue;
            };
            if !receipt["verifiedAtUtc"]
                .as_str()
                .is_some_and(|text| DateTime::parse_from_rfc3339(text).is_ok())
            {
                continue;
            }
            let head = head.to_ascii_lowercase();
            if confirmed.as_ref().is_some_and(|old| old != &head) {
                return None;
            }
            confirmed = Some(head);
        }
    }
    confirmed.map(|head| json!({"ref":"origin/main","head":head}))
}

fn explicit_next(body: &str) -> Option<Value> {
    let mut tasks = body.lines().filter_map(|line| {
        let value = line.trim().strip_prefix("next_task:")?.trim();
        let suffix = value.strip_prefix("T-")?;
        (!suffix.is_empty()
            && value.len() <= 64
            && suffix
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'-'))
        .then_some(value)
    });
    let first = tasks.next()?;
    tasks.all(|task| task == first).then(|| json!({"id":first}))
}

fn ledger_reference(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["md", "txt", "json"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
        && path
            .file_stem()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                let name = name.to_lowercase().replace(['_', ' '], "-");
                matches!(name.as_str(), "checklist" | "ledger")
                    || ["-checklist", "-ledger", "체크리스트", "원장"]
                        .iter()
                        .any(|suffix| name.ends_with(suffix))
            })
}

fn path_key(path: &str) -> String {
    if cfg!(windows) {
        path.replace('\\', "/").to_lowercase()
    } else {
        path.into()
    }
}

fn add_ledger(ledgers: &mut Vec<Value>, path: &Path, kind: &str, issues: &mut Vec<String>) {
    let Some(text) = path.to_str().filter(|s| !s.chars().any(char::is_control)) else {
        return;
    };
    let key = path_key(text);
    if !path.is_absolute()
        || ledgers
            .iter()
            .any(|v| v["path"].as_str().is_some_and(|p| path_key(p) == key))
    {
        return;
    }
    if kind == "local"
        && (is_unc(path) || !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !is_link(&m)))
    {
        issues.push(format!("등록한 로컬 작업 원장을 읽을 수 없습니다. {text}"));
        return;
    }
    ledgers.push(json!({"path":text,"kind":kind}));
}

impl KnowledgeService {
    pub(super) fn get_project_resume_documents(&self, project: &str) -> Result<Value> {
        let registry = self.engine.registry()?;
        let registration = registry["projects"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["id"] == project && p["archived"] != true)
            .ok_or("project unavailable")?;
        let mut handovers = Vec::new();
        let mut issues = Vec::new();
        let listing = self.list_report_handover_files(project)?;
        for folder in listing["folders"].as_array().into_iter().flatten() {
            let Some(root) = folder["root"].as_str().map(Path::new) else {
                continue;
            };
            if folder["error"].is_string() {
                issues.push(format!(
                    "연결한 핸드오버 폴더를 읽을 수 없습니다. {}",
                    root.display()
                ));
            }
            for file in folder["files"].as_array().into_iter().flatten() {
                let Some(name) = file["name"].as_str() else {
                    continue;
                };
                let filename = Path::new(name);
                if !filename
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("txt")
                    })
                {
                    continue;
                }
                let path = root.join(filename);
                let Ok(metadata) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if !metadata.is_file() || is_link(&metadata) {
                    continue;
                }
                let mut entry = json!({"path":path,"date":file["date"]});
                if let Ok(modified) = metadata.modified() {
                    entry["modifiedAt"] =
                        json!(DateTime::<Utc>::from(modified)
                            .to_rfc3339_opts(SecondsFormat::Nanos, true));
                }
                // shortcut: 큰 핸드오버는 경로만 반환하고, 큰 원문에서 메타데이터가 필요해지면 별도 색인을 사용한다.
                if let Some(body) = document_text(&path, 1024 * 1024) {
                    if let Some(remote) = previous_remote(&path, &body) {
                        entry["previousRemote"] = remote;
                    }
                    if let Some(task) = explicit_next(body.trim_start_matches('\u{feff}')) {
                        entry["nextTask"] = task;
                    }
                }
                handovers.push(entry);
            }
        }
        handovers.sort_by(|a, b| {
            b["date"]
                .as_str()
                .cmp(&a["date"].as_str())
                .then_with(|| b["modifiedAt"].as_str().cmp(&a["modifiedAt"].as_str()))
                .then_with(|| a["path"].as_str().cmp(&b["path"].as_str()))
        });
        handovers.dedup_by(|a, b| a["path"] == b["path"]);

        let mut ledgers = Vec::new();
        if let Some(path) = registration["checklistPath"].as_str().map(Path::new) {
            add_ledger(
                &mut ledgers,
                path,
                if is_unc(path) { "nas" } else { "local" },
                &mut issues,
            );
        }
        for path in registration["referenceDocuments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(Path::new)
            .filter(|p| ledger_reference(p))
        {
            add_ledger(
                &mut ledgers,
                path,
                if is_unc(path) { "nas" } else { "local" },
                &mut issues,
            );
        }
        if self
            .add_progress_ledgers(project, &mut ledgers, &mut issues)
            .is_err()
        {
            issues.push("DevDock에 연결된 진행률 집계 원장을 확인할 수 없습니다.".into());
        }
        Ok(json!({"handovers":handovers,"ledgers":ledgers,"issues":issues}))
    }

    fn add_progress_ledgers(
        &self,
        project: &str,
        ledgers: &mut Vec<Value>,
        issues: &mut Vec<String>,
    ) -> Result<()> {
        let progress = self.get_project_progress(project, None)?;
        let basis = &progress["basis"];
        let config = self.get_document_config()?;
        let db = self.db()?;
        let mut version = db
            .prepare(
                "SELECT d.source_id,json_extract(v.payload,'$.path')
             FROM document_versions v JOIN documents d USING(document_id)
             WHERE v.version_id=?1",
            )
            .map_err(err)?;
        for id in basis["sourceVersionIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let Some((source, relative)) = version
                .query_row([id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .optional()
                .map_err(err)?
            else {
                continue;
            };
            if !basis["authoritativeSourceIds"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id == &source))
            {
                continue;
            }
            let Some(source) = config["sources"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|s| {
                    s["sourceId"] == source
                        && s["enabled"] == true
                        && s["archived"] != true
                        && (s["scope"] == "global"
                            || (s["scope"] == "project" && s["projectId"] == project))
                })
            else {
                continue;
            };
            let Some((root, kind)) = source["root"].as_str().zip(source["location"].as_str())
            else {
                continue;
            };
            let path = Path::new(root).join(relative_path(&relative)?);
            let checklist_source = source["roles"]
                .as_array()
                .is_some_and(|roles| roles.iter().any(|role| role == "checklist"));
            if !checklist_source && !ledger_reference(&path) {
                continue;
            }
            add_ledger(ledgers, &path, kind, issues);
            if kind == "nas" && progress["sourceFreshness"] == "stale" {
                let warning = "NAS 집계 원장의 최근 상태를 확인할 수 없습니다. 표시한 경로의 접근 상태를 확인해 주세요.";
                if !issues.iter().any(|issue| issue == warning) {
                    issues.push(warning.into());
                }
            }
        }
        Ok(())
    }
}
