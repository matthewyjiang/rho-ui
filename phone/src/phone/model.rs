use base64::{Engine, engine::general_purpose::STANDARD};
use rho_mobile_core::PushOwnership;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedMachine {
    pub id: String,
    pub address: String,
    pub label: String,
    #[serde(default)]
    pub alternate_token: bool,
    #[serde(default)]
    pub push_on: bool,
    pub daemon_id: Option<String>,
    pub push_record: Option<PushRecord>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize)]
pub struct PushRecord {
    fingerprint: Option<String>,
    redeemed: bool,
    receipt: Receipt,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Receipt {
    Idle,
    Attempted,
    Registered,
}

pub(crate) fn fingerprint(token: &str) -> String {
    STANDARD.encode(Sha256::digest(token))
}

impl SavedMachine {
    pub fn ownership(&self, token: &str) -> PushOwnership {
        let Some(record) = &self.push_record else {
            return PushOwnership::default();
        };
        if record.fingerprint != Some(fingerprint(token)) {
            return PushOwnership::default();
        }
        PushOwnership {
            redeemed: record.redeemed,
            cleanup_due: match record.receipt {
                Receipt::Idle => false,
                Receipt::Attempted => record.redeemed,
                Receipt::Registered => true,
            },
        }
    }

    pub(crate) fn receipt(&mut self, token: &str, receipt: Receipt) {
        self.record(token, false, true);
        if let Some(record) = &mut self.push_record {
            record.receipt = receipt;
        }
    }

    pub fn token_account(&self) -> String {
        if self.alternate_token {
            format!("{}.alternate", self.id)
        } else {
            self.id.clone()
        }
    }

    pub fn readable(&self) -> bool {
        self.push_record
            .as_ref()
            .and_then(|record| record.fingerprint.as_ref())
            .is_none_or(|data| STANDARD.decode(data).is_ok())
    }

    pub fn record(&mut self, token: &str, redeemed: bool, same: bool) {
        let fingerprint = Some(fingerprint(token));
        if same
            && self
                .push_record
                .as_ref()
                .is_some_and(|r| r.fingerprint == fingerprint)
        {
            return;
        }
        self.push_record = Some(PushRecord {
            fingerprint,
            redeemed,
            receipt: Receipt::Idle,
            extra: self.push_record.take().map(|r| r.extra).unwrap_or_default(),
        });
    }

    pub fn committed_key(&self, data: &[u8]) -> Option<[u8; 32]> {
        #[derive(Deserialize)]
        struct Rotation {
            alternate: bool,
            before: String,
            after: String,
        }
        if let Ok(raw) = data.try_into() {
            return Some(raw);
        }
        let rotation: Rotation = serde_json::from_slice(data).ok()?;
        let encoded = if rotation.alternate == self.alternate_token {
            rotation.before
        } else {
            rotation.after
        };
        STANDARD.decode(encoded).ok()?.try_into().ok()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machines_file_commits_both_the_token_slot_and_the_rotation() {
        let machines: Vec<SavedMachine> = serde_json::from_str(
            r#"[
            {"id":"A","address":"a","label":"Old"},
            {"id":"B","address":"b","label":"New","pushOn":true,"alternateToken":true}
        ]"#,
        )
        .unwrap();
        assert!(!machines[0].push_on);
        assert!(machines[1].push_on);
        assert_eq!(machines[0].token_account(), "A");
        assert_eq!(machines[1].token_account(), "B.alternate");
        let rotation = br#"{"alternate":true,"before":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=","after":"AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI="}"#;
        assert_eq!(machines[0].committed_key(rotation), Some([2; 32]));
        assert_eq!(machines[1].committed_key(rotation), Some([1; 32]));
        assert_eq!(machines[1].committed_key(&[3; 32]), Some([3; 32]));
        assert_eq!(machines[1].committed_key(&[3; 31]), None);
        assert_eq!(
            machines[1].committed_key(br#"{"alternate":true,"before":"AQ==","after":"Ag=="}"#),
            None
        );
    }
}

#[cfg(test)]
#[path = "keep.rs"]
mod keep;
