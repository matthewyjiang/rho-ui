//! An edit of a provider's entry for a sign-in, undone when it fails.

use rho_ui_core::{BedrockSetup, ConfigTable, BEDROCK};
use serde_json::json;

use super::{block_on, connect, FakeDaemon, Script};

/// Undoing puts back the whole entry the edit found, or none, whatever else
/// changed in the table meanwhile, but leaves an entry someone else edited
/// since.
#[test]
fn undoing_a_provider_change_leaves_others_edits() {
    let found = json!({ "region": "eu-west-1", "cache": "long" });
    let theirs = json!({ "region": "ap-south-1" });
    let cases = [
        ("added", None, None, None),
        ("changed", Some(&found), None, Some(&found)),
        ("edited since", Some(&found), Some(&theirs), Some(&theirs)),
    ];
    for (case, before, edited, after) in cases {
        let fake = FakeDaemon::start(Script::default());
        let edit = |key, value| fake.edit_config_table(ConfigTable::Providers, key, value);
        edit(BEDROCK, before.cloned());
        block_on(async {
            let (daemon, _events) = connect(&fake).await;
            let setup = BedrockSetup {
                region: "us-west-2".to_owned(),
                profile: Some("work".to_owned()),
            };
            let planned = daemon.plan_bedrock(&setup).await.expect("a plan");
            let change = planned.expect("something to change");
            let made = daemon.make_provider_change(&change).await;
            made.expect("the change lands");
            assert_ne!(fake.bedrock_entry().as_ref(), before, "{case}");

            edit("acme", Some(json!({ "base_url": "http://acme" })));
            if let Some(edited) = edited {
                edit(BEDROCK, Some(edited.clone()));
            }
            let undone = daemon.undo_provider_change(&change).await;
            undone.expect("it is undone");
        });
        assert_eq!(fake.bedrock_entry().as_ref(), after, "{case}");
        let acme = fake.config_table_entry(ConfigTable::Providers, "acme");
        assert!(acme.is_some(), "{case}: another's entry stays");
    }
}
