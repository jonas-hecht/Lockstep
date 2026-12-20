//! The sync decision table, see docs/protocol.md "Sync algorithm".

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    InSync,
    Download,
    DeleteLocal,
    /// Upload with `If-Match: base`.
    Upload,
    /// Upload with `If-None-Match: *`.
    Create,
    /// Delete with `If-Match: base`.
    DeleteRemote,
    Conflict,
}

pub fn decide(base: Option<&str>, local: Option<&str>, remote: Option<&str>) -> Action {
    if local == remote {
        return Action::InSync;
    }
    if local == base {
        return if remote.is_none() { Action::DeleteLocal } else { Action::Download };
    }
    if remote == base {
        return match (local, base) {
            (None, _) => Action::DeleteRemote,
            (Some(_), None) => Action::Create,
            (Some(_), Some(_)) => Action::Upload,
        };
    }
    match (local, remote) {
        (None, _) => Action::Download,
        (_, None) => Action::Create,
        _ => Action::Conflict,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn shared_decision_vectors() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../test-vectors/sync/decisions.json");
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        for c in v["cases"].as_array().unwrap() {
            let action = decide(c["base"].as_str(), c["local"].as_str(), c["remote"].as_str());
            let expected = match c["action"].as_str().unwrap() {
                "in_sync" => Action::InSync,
                "download" => Action::Download,
                "delete_local" => Action::DeleteLocal,
                "upload" => Action::Upload,
                "create" => Action::Create,
                "delete_remote" => Action::DeleteRemote,
                "conflict" => Action::Conflict,
                other => panic!("unknown action {other}"),
            };
            assert_eq!(action, expected, "{}", c["name"]);
        }
    }
}
