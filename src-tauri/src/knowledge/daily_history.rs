// 일별 대표 기록을 선택하고 집계 범위를 확인해 차트 구간을 나눈다.
use super::{err, progress, scanner, Result};
use chrono::{DateTime, FixedOffset, NaiveDate};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

pub(super) struct StoredPoint {
    pub point: Value,
    pub batch_id: Option<String>,
}

pub(super) fn precedence(point: &Value) -> (u8, Option<DateTime<FixedOffset>>) {
    let rank = match point["origin"].as_str() {
        Some("correction") => 3,
        Some("observed") => 2,
        Some("reconstructed") if point["approvedCurrent"] == true => 2,
        _ => 1,
    };
    let captured_at = point["capturedAt"]
        .as_str()
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok());
    (rank, captured_at)
}

pub(super) fn fingerprint(basis: &Value) -> Option<String> {
    let tasks = basis["tasks"].as_array()?;
    let mut parents = HashMap::with_capacity(tasks.len());
    for task in tasks {
        let parent = task["parentId"].as_str();
        if parents.insert(task["taskId"].as_str()?, parent).is_some()
            || !progress::valid_state(task["state"].as_str()?)
            || (parent.is_none() && !task["parentId"].is_null())
        {
            return None;
        }
    }
    let mut paths = HashMap::with_capacity(tasks.len());
    for (&id, &parent) in &parents {
        let mut path = Vec::new();
        let mut ancestor = parent;
        while let Some(parent_id) = ancestor {
            if path.len() >= tasks.len() {
                return None;
            }
            path.push(parent_id);
            ancestor = *parents.get(parent_id)?;
        }
        paths.insert(id, path);
    }
    let mut members = progress::counted_leaves(basis)
        .into_iter()
        .map(|task| {
            let id = task["taskId"].as_str()?;
            Some((id, task["title"].as_str()?, paths.remove(id)?))
        })
        .collect::<Option<Vec<_>>>()?;
    members.sort_unstable();
    let structure = serde_json::to_vec(&(basis["kind"].as_str()?, members)).ok()?;
    Some(scanner::sha256(&structure))
}

struct Definitions(BTreeMap<i64, Value>);

impl Definitions {
    fn load(c: &Connection, project: &str, basis: &str) -> Result<Self> {
        let mut bases = c
            .prepare(
                "SELECT version,payload FROM progress_bases WHERE project_id=?1 AND basis_id=?2",
            )
            .map_err(err)?;
        let mut definitions = BTreeMap::new();
        let mut rows = bases.query(params![project, basis]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let version = row.get(0).map_err(err)?;
            let payload: String = row.get(1).map_err(err)?;
            definitions.insert(
                version,
                serde_json::from_str::<Value>(&payload).map_err(err)?,
            );
        }
        // 이전 포인트에는 작업 상태의 개정 번호가 없어서, 구조를 바꾼 이벤트가 있으면 시점을 확정할 수 없다.
        let mut events = c.prepare("SELECT version,task_id,payload FROM basis_task_events WHERE project_id=?1 AND basis_id=?2").map_err(err)?;
        let mut rows = events.query(params![project, basis]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let version = row.get(0).map_err(err)?;
            let Some(definition) = definitions.get(&version) else {
                continue;
            };
            let task_id: String = row.get(1).map_err(err)?;
            let payload: String = row.get(2).map_err(err)?;
            let event: Value = serde_json::from_str(&payload).map_err(err)?;
            let original = definition["tasks"]
                .as_array()
                .and_then(|tasks| tasks.iter().find(|task| task["taskId"] == task_id));
            if original.is_none_or(|task| {
                task["title"] != event["title"]
                    || task["parentId"] != event["parentId"]
                    || (task["state"] == "cancelled") != (event["state"] == "cancelled")
            }) {
                definitions.remove(&version);
            }
        }
        Ok(Self(definitions))
    }
}

enum Scope {
    Known(String),
    Legacy {
        version: i64,
        tracking_basis: Option<String>,
    },
    Unknown,
}

fn snapshot_scope(
    c: &Connection,
    project: &str,
    basis: &str,
    stored: &StoredPoint,
    current: &Value,
) -> Result<Option<Value>> {
    let Some(batch) = &stored.batch_id else {
        return Ok(None);
    };
    let mut stmt = c.prepare(
        "SELECT DISTINCT candidate.payload FROM import_batch_items item
           JOIN import_candidates candidate USING(candidate_id)
           JOIN analysis_jobs job USING(job_id)
          WHERE item.batch_id=?1 AND job.project_id=?2 AND json_extract(job.payload,'$.basisId')=?3
            AND candidate.kind='historicalSnapshot'
            AND json_extract(candidate.payload,'$.proposedChanges.coverage')='complete'
            AND json_extract(candidate.payload,'$.proposedChanges.basisVersion')=?4
            AND COALESCE(json_extract(candidate.payload,'$.effectiveDate'),json_extract(candidate.payload,'$.workDate'))=?5",
    ).map_err(err)?;
    let mut rows = stmt
        .query(params![
            batch,
            project,
            basis,
            stored.point["basisVersion"].as_i64(),
            stored.point["date"].as_str()
        ])
        .map_err(err)?;
    let Some(row) = rows.next().map_err(err)? else {
        return Ok(None);
    };
    let payload: String = row.get(0).map_err(err)?;
    if rows.next().map_err(err)?.is_some() {
        return Ok(None);
    }
    let candidate: Value = serde_json::from_str(&payload).map_err(err)?;
    let Some(changes) = candidate["proposedChanges"]["tasks"].as_array() else {
        return Ok(None);
    };
    let mut snapshot = current.clone();
    let Some(tasks) = snapshot["tasks"].as_array_mut() else {
        return Ok(None);
    };
    if changes.len() != tasks.len() {
        return Ok(None);
    }
    for task in tasks {
        let mut matching = changes
            .iter()
            .filter(|change| change["taskId"] == task["taskId"]);
        let Some(state) = matching.next().and_then(|change| change["state"].as_str()) else {
            return Ok(None);
        };
        if matching.next().is_some() || !progress::valid_state(state) {
            return Ok(None);
        }
        task["state"] = json!(state);
    }
    Ok(Some(snapshot))
}

struct DailyPoint<'a> {
    point: &'a Value,
    version: i64,
    total: u64,
    scope: Scope,
}

impl DailyPoint<'_> {
    fn boundary_from(&self, previous: &Self) -> Option<&'static str> {
        if self.total != previous.total {
            return Some("scopeChanged");
        }
        match (&self.scope, &previous.scope) {
            (Scope::Known(a), Scope::Known(b)) => (a != b).then_some("scopeChanged"),
            (
                Scope::Legacy {
                    version: a_version,
                    tracking_basis: a,
                },
                Scope::Legacy {
                    version: b_version,
                    tracking_basis: b,
                },
            ) if a_version == b_version => {
                if a == b {
                    None
                } else if a.is_some() && b.is_some() {
                    Some("scopeChanged")
                } else {
                    Some("scopeUnknown")
                }
            }
            _ => Some("scopeUnknown"),
        }
    }
}

pub(super) fn valid_total(point: &Value) -> Option<u64> {
    let counts = &point["counts"];
    let total = counts["total"].as_u64()?;
    let verified = counts["verified"].as_u64()?;
    let reported = counts["reportedComplete"].as_u64()?;
    let mut accounted = verified.checked_add(reported)?;
    for key in ["inProgress", "blocked"] {
        if counts[key].is_null() && point["coverage"] == "legacyUnknown" {
            continue;
        }
        accounted = accounted.checked_add(counts[key].as_u64()?)?;
    }
    (accounted <= total).then_some(total)
}

pub(super) fn timeline(
    c: &Connection,
    project: &str,
    basis: &str,
    raw: &[StoredPoint],
) -> Result<Vec<Value>> {
    let mut by_date = BTreeMap::<&str, Vec<DailyPoint<'_>>>::new();
    let mut definitions = None;
    for stored in raw {
        let point = &stored.point;
        let (Some(date), Some(version), Some(total)) = (
            point["date"].as_str(),
            point["basisVersion"].as_i64(),
            valid_total(point),
        ) else {
            continue;
        };
        if version < 0
            || NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err()
            || precedence(point).1.is_none()
        {
            continue;
        }
        let scope = match point["coverage"].as_str() {
            Some("legacyUnknown") => Scope::Legacy {
                version,
                tracking_basis: point["trackingBasis"].as_str().map(str::to_owned),
            },
            Some("complete") => {
                let fingerprint = if let Some(saved) =
                    point["scopeFingerprint"].as_str().filter(|f| !f.is_empty())
                {
                    Some(saved.to_owned())
                } else {
                    if definitions.is_none() {
                        definitions = Some(Definitions::load(c, project, basis)?);
                    }
                    let definition = definitions.as_ref().and_then(|d| d.0.get(&version));
                    let historical = point["origin"] == "correction"
                        || (point["origin"] == "reconstructed" && point["approvedCurrent"] != true);
                    let snapshot = if historical {
                        match definition {
                            Some(definition) => {
                                snapshot_scope(c, project, basis, stored, definition)?
                            }
                            None => None,
                        }
                    } else {
                        None
                    };
                    let frozen = if historical {
                        snapshot.as_ref()
                    } else {
                        definition
                    };
                    frozen
                        .filter(|scope| progress::counted_leaves(scope).len() as u64 == total)
                        .and_then(fingerprint)
                };
                fingerprint.map(Scope::Known).unwrap_or(Scope::Unknown)
            }
            _ => continue,
        };
        by_date.entry(date).or_default().push(DailyPoint {
            point,
            version,
            total,
            scope,
        });
    }

    let mut points = Vec::with_capacity(by_date.len());
    let mut previous = None;
    let mut segment = 1;
    for same_day in by_date.values() {
        let Some(anchor) = same_day
            .iter()
            .max_by_key(|point| (point.version, precedence(point.point)))
        else {
            continue;
        };
        let current = same_day
            .iter()
            .filter(|point| {
                point.version == anchor.version || point.boundary_from(anchor).is_none()
            })
            .max_by_key(|point| precedence(point.point))
            .unwrap_or(anchor);
        let mut point = current.point.clone();
        if let Some(boundary) = previous.and_then(|previous| current.boundary_from(previous)) {
            segment += 1;
            point["boundary"] = json!(boundary);
        }
        point["segmentId"] = json!(format!("segment-{segment}"));
        points.push(point);
        previous = Some(current);
    }
    Ok(points)
}
