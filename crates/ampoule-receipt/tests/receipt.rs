//! Signed receipts (ADR 0019): what verifies, what does not, and the key.

use std::path::PathBuf;

use ampoule_receipt::{receipt_json, signed_bytes, verify, ReceiptKey};
use ampoule_sandbox::{
    Access, Changeset, ChecksRecord, CommandRecord, Decision, GrantRecord, GrantTransport,
    GuestExit, Host, IgnoredCount, Receipt, SecretBinding, ToolchainRecord,
};
use serde_json::{json, Value as Json};

fn receipt() -> Receipt {
    Receipt {
        image_digest: "a".repeat(64),
        grants: vec![
            GrantRecord {
                host: PathBuf::from("/copies/1/root"),
                guest: "/work".into(),
                access: Access::ReadWrite,
                transport: GrantTransport::Share,
                image_digest: None,
                skipped: 0,
            },
            GrantRecord {
                host: PathBuf::from("/home/me/vendor"),
                guest: "/vendor".into(),
                access: Access::ReadOnly,
                transport: GrantTransport::Disk,
                image_digest: Some("d".repeat(64)),
                skipped: 2,
            },
        ],
        hosts: vec![ampoule_sandbox::HostRule::Name(
            Host::new("crates.io").unwrap(),
        )],
        bindings: vec![SecretBinding {
            name: "TOKEN".into(),
            hosts: vec![Host::new("crates.io").unwrap()],
        }],
        decisions: vec![Decision {
            host: "crates.io".into(),
            port: 80,
            path: "/api".into(),
            allowed: true,
            allowed_by: Some("crates.io".into()),
            address: Some("93.184.216.34".parse().unwrap()),
            substitutions: 1,
        }],
        changeset: Changeset {
            added: vec![PathBuf::from("new.txt")],
            changed: vec![],
            deleted: vec![],
        },
        checks: ChecksRecord {
            build: "ampoule-agent 0.1.0".into(),
            interfaces: vec![],
            mounts: vec![("/work".into(), false)],
        },
        ports: vec![11434],
        toolchains: vec![ToolchainRecord {
            tool: "go".into(),
            version: "1.27.4".into(),
            digest: "b".repeat(64),
            image_digest: "c".repeat(64),
            resolved: true,
        }],
        ignored: IgnoredCount {
            added: 2305,
            changed: 0,
            deleted: 1,
        },
        commands: vec![
            CommandRecord {
                argv: vec!["make".into(), "test".into()],
                exit: GuestExit::Code(0),
            },
            CommandRecord {
                argv: vec!["sleep".into(), "9".into()],
                exit: GuestExit::TimedOut,
            },
        ],
    }
}

fn signed(key: &ReceiptKey) -> Json {
    let receipt = receipt_json(&receipt());
    json!({"receipt": receipt, "signature": key.sign(&receipt).unwrap()})
}

fn new_key() -> (tempfile::TempDir, ReceiptKey) {
    let dir = tempfile::tempdir().unwrap();
    let key = ReceiptKey::load_or_create(&dir.path().join("keys/receipt.key")).unwrap();
    (dir, key)
}

#[test]
fn the_signed_bytes_of_a_receipt_are_pinned() {
    let bytes = signed_bytes(&receipt_json(&receipt())).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(
        text,
        format!(
            "ampoule-receipt-9\n{{\"bindings\":[{{\"hosts\":[\"crates.io\"],\"name\":\"TOKEN\"}}],\"changeset\":{{\"added\":[\"new.txt\"],\"changed\":[],\"deleted\":[]}},\"checks\":{{\"build\":\"ampoule-agent 0.1.0\",\"interfaces\":[],\"mounts\":[{{\"path\":\"/work\",\"read_only\":false}}]}},\"commands\":[{{\"argv\":[\"make\",\"test\"],\"exit\":{{\"code\":0}}}},{{\"argv\":[\"sleep\",\"9\"],\"exit\":{{\"timed_out\":true}}}}],\"decisions\":[{{\"address\":\"93.184.216.34\",\"allowed\":true,\"allowed_by\":\"crates.io\",\"host\":\"crates.io\",\"path\":\"/api\",\"port\":80,\"substitutions\":1}}],\"grants\":[{{\"access\":\"rw\",\"guest\":\"/work\",\"host\":\"/copies/1/root\",\"transport\":\"share\"}},{{\"access\":\"ro\",\"guest\":\"/vendor\",\"host\":\"/home/me/vendor\",\"image_digest\":\"{}\",\"skipped\":2,\"transport\":\"disk\"}}],\"hosts\":[\"crates.io\"],\"ignored\":{{\"added\":2305,\"changed\":0,\"deleted\":1}},\"image_digest\":\"{}\",\"ports\":[11434],\"toolchains\":[{{\"digest\":\"{}\",\"image_digest\":\"{}\",\"resolved\":true,\"tool\":\"go\",\"version\":\"1.27.4\"}}]}}",
            "d".repeat(64),
            "a".repeat(64),
            "b".repeat(64),
            "c".repeat(64)
        )
    );
}

#[test]
fn a_signed_receipt_verifies_with_the_key_that_signed_it() {
    let (_dir, key) = new_key();
    let verified = verify(&signed(&key)).unwrap();
    assert_eq!(verified.public_key, key.public_key());
}

#[test]
fn a_changed_receipt_or_signature_does_not_verify() {
    let (_dir, key) = new_key();
    let mut changed = signed(&key);
    changed["receipt"]["decisions"][0]["allowed"] = json!(false);
    assert_eq!(verify(&changed).unwrap_err().code(), "receipt_invalid");

    let mut forged = signed(&key);
    let value = forged["signature"]["value"].as_str().unwrap().to_string();
    let flipped = if value.starts_with('0') { "1" } else { "0" };
    forged["signature"]["value"] = json!(format!("{flipped}{}", &value[1..]));
    assert_eq!(verify(&forged).unwrap_err().code(), "receipt_invalid");

    let (_other_dir, other) = new_key();
    let mut swapped = signed(&key);
    swapped["signature"]["public_key"] = json!(other.public_key());
    assert_eq!(verify(&swapped).unwrap_err().code(), "receipt_invalid");

    let mut unsigned = signed(&key);
    unsigned.as_object_mut().unwrap().remove("signature");
    assert_eq!(verify(&unsigned).unwrap_err().code(), "receipt_invalid");

    let mut other_algorithm = signed(&key);
    other_algorithm["signature"]["algorithm"] = json!("rsa");
    assert_eq!(
        verify(&other_algorithm).unwrap_err().code(),
        "receipt_invalid"
    );
}

#[test]
fn a_document_that_is_not_a_runs_is_malformed() {
    assert_eq!(
        verify(&json!({"x": 1})).unwrap_err().code(),
        "receipt_malformed"
    );
    assert_eq!(
        verify(&json!({"receipt": {}, "signature": {"algorithm": "ed25519"}}))
            .unwrap_err()
            .code(),
        "receipt_malformed"
    );
}

#[test]
fn the_key_is_made_once_private_and_reused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys/receipt.key");
    let first = ReceiptKey::load_or_create(&path).unwrap();
    let again = ReceiptKey::load_or_create(&path).unwrap();
    assert_eq!(first.public_key(), again.public_key());
    assert!(!format!("{first:?}").contains(&std::fs::read_to_string(&path).unwrap()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
    }
}

#[cfg(unix)]
#[test]
fn a_key_file_others_can_read_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys/receipt.key");
    ReceiptKey::load_or_create(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        ReceiptKey::load_or_create(&path).unwrap_err().code(),
        "receipt_key"
    );
}
