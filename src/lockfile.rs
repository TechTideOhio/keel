use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{KeelError, Result};
use crate::spec::KeelSpec;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseLockEntry {
    pub case_id: String,
    pub stratum: String,
    pub case_digest: String,
    pub trajectory_file: String,
    pub trajectory_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeelLockfile {
    pub format_version: String,
    pub suite_id: String,
    pub suite_version: String,
    pub suite_digest: String,
    pub cases: BTreeMap<String, CaseLockEntry>,
    pub overall_lock_digest: String,
}

pub fn generate_lockfile(spec: &KeelSpec, root_dir: &Path) -> Result<KeelLockfile> {
    let mut suite_hasher = Sha256::new();
    suite_hasher.update(spec.suite.id.as_bytes());
    suite_hasher.update(spec.suite.version.as_bytes());
    for (s, w) in &spec.strata {
        suite_hasher.update(s.as_bytes());
        suite_hasher.update(w.to_bits().to_le_bytes());
    }
    let suite_digest = hex_digest(suite_hasher.finalize().as_slice());

    let mut overall_hasher = Sha256::new();
    overall_hasher.update(suite_digest.as_bytes());

    let mut case_entries = BTreeMap::new();

    for case in &spec.cases {
        let mut case_hasher = Sha256::new();
        case_hasher.update(case.id.as_bytes());
        case_hasher.update(case.title.as_bytes());
        case_hasher.update(case.stratum.as_bytes());
        case_hasher.update((case.optimal_steps as u64).to_le_bytes());
        case_hasher.update((case.max_steps as u64).to_le_bytes());
        for ref_step in &case.reference_steps {
            case_hasher.update(ref_step.tool_name.as_bytes());
            case_hasher.update([if ref_step.optional { 1 } else { 0 }]);
        }
        let case_digest = hex_digest(case_hasher.finalize().as_slice());

        let traj_path = spec.resolve_trajectory_path(case, root_dir);
        if !traj_path.exists() {
            return Err(KeelError::EvidenceMissing {
                path: traj_path,
                reason: format!("trajectory file for case '{}' is missing", case.id),
            });
        }
        let traj_bytes = std::fs::read(&traj_path).map_err(|e| KeelError::Io {
            path: traj_path.clone(),
            source: e,
        })?;

        let mut traj_hasher = Sha256::new();
        traj_hasher.update(&traj_bytes);
        let trajectory_digest = hex_digest(traj_hasher.finalize().as_slice());

        overall_hasher.update(case_digest.as_bytes());
        overall_hasher.update(trajectory_digest.as_bytes());

        case_entries.insert(
            case.id.clone(),
            CaseLockEntry {
                case_id: case.id.clone(),
                stratum: case.stratum.clone(),
                case_digest,
                trajectory_file: case.trajectory_file.clone(),
                trajectory_digest,
            },
        );
    }

    let overall_lock_digest = hex_digest(overall_hasher.finalize().as_slice());

    Ok(KeelLockfile {
        format_version: "sha256-framed-v1".to_string(),
        suite_id: spec.suite.id.clone(),
        suite_version: spec.suite.version.clone(),
        suite_digest,
        cases: case_entries,
        overall_lock_digest,
    })
}

pub fn verify_lockfile(
    spec: &KeelSpec,
    root_dir: &Path,
    lockfile_path: &Path,
) -> Result<KeelLockfile> {
    if !lockfile_path.exists() {
        return Err(KeelError::EvidenceMissing {
            path: lockfile_path.to_path_buf(),
            reason: "lockfile does not exist".to_string(),
        });
    }

    let content = std::fs::read_to_string(lockfile_path).map_err(|e| KeelError::Io {
        path: lockfile_path.to_path_buf(),
        source: e,
    })?;
    let expected: KeelLockfile =
        serde_json::from_str(&content).map_err(|e| KeelError::JsonParse {
            path: lockfile_path.to_path_buf(),
            message: e.to_string(),
        })?;

    let actual = generate_lockfile(spec, root_dir)?;

    if expected.suite_digest != actual.suite_digest {
        return Err(KeelError::LockfileDrift {
            path: lockfile_path.to_path_buf(),
            expected: expected.suite_digest,
            actual: actual.suite_digest,
        });
    }

    if expected.overall_lock_digest != actual.overall_lock_digest {
        return Err(KeelError::LockfileDrift {
            path: lockfile_path.to_path_buf(),
            expected: expected.overall_lock_digest,
            actual: actual.overall_lock_digest,
        });
    }

    Ok(actual)
}

fn hex_digest(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}
